"""Public installation assets shared by all shops at the same origin."""

from __future__ import annotations

import asyncio
import base64
import io
import json
import secrets
from pathlib import Path
from typing import Annotated, Any, Literal

from fastapi import APIRouter, Depends, Form, HTTPException, UploadFile
from fastapi.responses import Response
from PIL import Image, ImageOps
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.api.deps import DB, StaffContext, require
from paurubot.audit.log import record
from paurubot.core.shops import lock_shop, root_shop
from paurubot.db.models import ShopSetting
from paurubot.db.session import get_sessionmaker

router = APIRouter(prefix="/api/admin/install-brand", tags=["admin"])
Target = Literal["app", "admin"]
Writer = Annotated[StaffContext, Depends(require("settings.write"))]
SIZES = {
    "icon-192.png": 192,
    "icon-512.png": 512,
    "icon-maskable-512.png": 512,
    "apple-touch-icon.png": 180,
    "favicon.png": 32,
}
LIMIT = 2 * 1024 * 1024


def icons(raw: bytes) -> dict[str, str]:
    with Image.open(io.BytesIO(raw), formats=["PNG", "JPEG", "WEBP"]) as img:
        if (
            min(img.size) < 1
            or max(img.size) > 8192
            or max(img.size) > min(img.size) * 16
            or img.width * img.height > 12_000_000
            or getattr(img, "is_animated", False)
        ):
            raise ValueError
        source = ImageOps.exif_transpose(img).convert("RGBA")
    result = {}
    for filename, size in SIZES.items():
        mask = "maskable" in filename
        side = 288 if mask else size
        scaled = ImageOps.contain(source, (side, side), Image.Resampling.LANCZOS)
        opaque = mask or filename == "apple-touch-icon.png"
        canvas = Image.new("RGBA", (size, size), "white" if opaque else (0, 0, 0, 0))
        canvas.alpha_composite(scaled, ((size - scaled.width) // 2, (size - scaled.height) // 2))
        output = io.BytesIO()
        canvas.save(output, "PNG")
        result[filename] = base64.b64encode(output.getvalue()).decode("ascii")
    return result


async def read(db: AsyncSession, shop_id: int, target: str) -> dict[str, Any]:
    return (
        await db.scalar(
            select(ShopSetting.value).where(
                ShopSetting.shop_id == shop_id, ShopSetting.key == "install_" + target
            )
        )
        or {}
    )


def summary(data: dict[str, Any]) -> dict[str, Any]:
    return {
        "name": data.get("name", ""),
        "custom": bool(data.get("icons")),
        "revision": data.get("revision", ""),
    }


@router.get("/{target}")
async def current(target: Target, ctx: Writer, db: DB) -> dict[str, Any]:
    shop = await root_shop(db)
    if not shop or shop.id != ctx.shop_id or ctx.scoped:
        return {"available": False}
    return {"available": True, **summary(await read(db, shop.id, target))}


@router.post("/{target}")
async def update(
    target: Target,
    ctx: Writer,
    db: DB,
    name: Annotated[str, Form(max_length=60)] = "",
    reset_icon: Annotated[bool, Form()] = False,
    image: UploadFile | None = None,
) -> dict[str, Any]:
    shop = await root_shop(db)
    if not shop or shop.id != ctx.shop_id or ctx.scoped:
        raise HTTPException(403, "install_root_only")
    generated = None
    if image:
        raw = await image.read(LIMIT + 1)
        if len(raw) > LIMIT:
            raise HTTPException(413, "install_image_invalid")
        try:
            generated = await asyncio.to_thread(icons, raw)
        except (ValueError, OSError, Image.DecompressionBombError, SyntaxError) as exc:
            raise HTTPException(422, "install_image_invalid") from exc
    await lock_shop(db, shop.id)
    previous = await read(db, shop.id, target)
    data = {
        "name": " ".join(name.split()),
        "revision": secrets.token_hex(8),
        "icons": generated or ({} if reset_icon else previous.get("icons", {})),
    }
    await db.merge(ShopSetting(shop_id=shop.id, key="install_" + target, value=data))
    await record(
        db,
        shop_id=shop.id,
        actor=ctx.actor,
        action="settings.update",
        entity="install_" + target,
        before=summary(previous),
        after=summary(data),
    )
    return summary(data)


async def asset(target: str, path: str, candidate: Path) -> Response | None:
    if path not in SIZES and path != "manifest.webmanifest":
        return None
    async with get_sessionmaker()() as db:
        shop = await root_shop(db)
        if not shop:
            return None
        data = await read(db, shop.id, target)
    if not data:
        return None
    headers = {"Cache-Control": "no-cache"}
    if path == "manifest.webmanifest":
        manifest = json.loads(await asyncio.to_thread(candidate.read_text, encoding="utf-8"))
        if data.get("name"):
            manifest["name"] = manifest["short_name"] = data["name"]
        for icon in manifest.get("icons", []):
            icon["src"] += "?v=" + data["revision"]
        return Response(
            json.dumps(manifest, ensure_ascii=False), media_type="application/manifest+json", headers=headers
        )
    if encoded := data.get("icons", {}).get(path):
        return Response(base64.b64decode(encoded), media_type="image/png", headers=headers)
    return None
