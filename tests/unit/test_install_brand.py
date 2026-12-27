import io
import shutil
from pathlib import Path

import httpx
from PIL import Image

from paurubot.api.app import create_app
from paurubot.api.install_brand import SIZES
from paurubot.auth.staff import create_staff
from paurubot.core.shops import root_shop
from paurubot.db.models import StaffRole
from tests import factories


async def test_install_assets(session, tmp_path, monkeypatch):  # type: ignore[no-untyped-def]
    src = Path(__file__).parents[2] / "frontend" / "public"
    shutil.copytree(src, tmp_path / "build")
    monkeypatch.setenv("FRONTEND_DIR", str(tmp_path / "build"))
    shop = await root_shop(session) or await factories.shop(session)
    await create_staff(
        session, shop.id, role=StaffRole.OWNER, username="install_owner", password="a-very-strong-pass"
    )
    await session.commit()
    transport = httpx.ASGITransport(app=create_app(), client=("10.4.4.4", 5000))
    async with httpx.AsyncClient(transport=transport, base_url="http://t") as client:
        login = await client.post(
            "/api/auth/login", json={"username": "install_owner", "password": "a-very-strong-pass"}
        )
        headers = {"x-csrf-token": login.json()["csrf_token"]}
        path = "/api/admin/install-brand/app"
        buf = io.BytesIO()
        Image.new("RGB", (800, 600), "red").save(buf, "PNG")
        result = await client.post(
            path,
            headers=headers,
            data={"name": "فروشگاه"},
            files={"image": ("logo.png", buf.getvalue(), "image/png")},
        )
        assert result.status_code == 200, result.text
        assert result.json()["custom"]
        assert (
            await client.post(path, headers=headers, files={"image": ("bad.png", b"invalid", "image/png")})
        ).status_code == 422
        assert (await client.get(path)).json()["name"] == "فروشگاه"
        result = await client.post(path, headers=headers, data={"name": "نسخه دوم"})
        assert result.json()["custom"]
        shutil.copytree(src, tmp_path / "new")
        monkeypatch.setenv("FRONTEND_DIR", str(tmp_path / "new"))
        async with httpx.AsyncClient(
            transport=httpx.ASGITransport(app=create_app()), base_url="http://t"
        ) as public:
            manifest = (await public.get("/app/manifest.webmanifest")).json()
            assert manifest["name"] == manifest["short_name"] == "نسخه دوم"
            assert manifest["icons"][0]["src"].endswith("?v=" + result.json()["revision"])
            assert (await public.get("/admin/manifest.webmanifest")).json()["name"] == "Pauru Admin"
            for filename, size in SIZES.items():
                image = Image.open(io.BytesIO((await public.get("/app/" + filename)).content))
                assert image.size == (size, size)
                assert image.getpixel((size // 2, size // 2))[:3] == (255, 0, 0)
        reset = await client.post(path, headers=headers, data={"reset_icon": "true"})
        assert not reset.json()["custom"]
        assert (await client.get("/app/icon-192.png")).content == (src / "app" / "icon-192.png").read_bytes()


async def test_other_shop_cannot_replace_install_assets(session):  # type: ignore[no-untyped-def]
    root = await root_shop(session) or await factories.shop(session)
    other = await factories.shop(session)
    assert root.id != other.id
    credentials = {"username": "other_install_owner", "password": "other-owner-example-pass"}
    await create_staff(session, other.id, role=StaffRole.OWNER, **credentials)
    await session.commit()
    transport = httpx.ASGITransport(app=create_app(), client=("10.4.4.5", 5000))
    async with httpx.AsyncClient(transport=transport, base_url="http://t") as client:
        login = await client.post("/api/auth/login", json=credentials)
        response = await client.post(
            "/api/admin/install-brand/app",
            headers={"x-csrf-token": login.json()["csrf_token"]},
            data={"name": "Other"},
        )
        assert response.status_code == 403
        assert response.json()["error"] == "install_root_only"
