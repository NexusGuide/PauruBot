"""Exercise the development Mini App with synthetic identities, without Telegram calls."""

import asyncio
import json
import os
import secrets
import sys
import time
from urllib.parse import urlsplit
from uuid import uuid4

import httpx
from sqlalchemy import select, text
from sqlalchemy.ext.asyncio import AsyncSession, create_async_engine

from paurubot.db import models as m
from paurubot.db.base import Base
from paurubot.security.tokens import sign_init_data


async def main():
    url = os.environ["DATABASE_URL"]
    db = urlsplit(url)
    if (
        db.hostname != "127.0.0.1"
        or not db.path.endswith("_test")
        or db.query
        or urlsplit(os.environ["REDIS_URL"]).hostname != "127.0.0.1"
    ):
        raise ValueError("use local disposable services")
    engine = create_async_engine(url)
    schema = "mini_" + uuid4().hex
    token = secrets.token_urlsafe(32)
    user = secrets.randbelow(10**12) + 1
    now = str(int(time.time()))
    raw = sign_init_data(
        {"auth_date": now, "user": json.dumps({"id": user, "language_code": "fa-IR"})}, token
    )

    def contact(uid, phone):
        return {
            "response": sign_init_data(
                {"auth_date": now, "contact": json.dumps({"user_id": uid, "phone_number": phone})}, token
            )
        }

    async with engine.connect() as conn:
        await conn.execute(text(f"CREATE SCHEMA {schema}"))
        await conn.commit()
        proc = None
        try:
            await conn.execute(text(f"SET search_path TO {schema}"))
            await conn.run_sync(Base.metadata.create_all)
            await conn.commit()
            async with AsyncSession(conn) as session:
                session.add(m.Shop(title="Test", bot_username="test_bot"))
                await session.flush()
                session.add_all(
                    [
                        m.ShopSetting(shop_id=1, key=k, value=v)
                        for k, v in {
                            "require_phone": True,
                            "phone_country_codes": ["98"],
                            "terms_required": True,
                            "terms_version": 3,
                        }.items()
                    ]
                )
                await session.commit()
            env = dict(
                os.environ,
                DATABASE_URL=url + "?options=-csearch_path%3D" + schema,
                ENVIRONMENT="test",
                PAURU_RUST_WEBAPP="1",
                PAURU_RUST_PORT="0",
                BOT_TOKEN=token,
                OWNER_TELEGRAM_IDS="",
                MASTER_KEY=secrets.token_urlsafe(40),
            )
            proc = await asyncio.create_subprocess_exec(sys.argv[1], env=env, stderr=asyncio.subprocess.PIPE)
            line = await asyncio.wait_for(proc.stderr.readline(), 10)
            port = int(line.decode().strip().rsplit(":", 1)[1])
            async with httpx.AsyncClient(
                base_url=f"http://127.0.0.1:{port}/api/webapp/", trust_env=False
            ) as c:
                assert (await c.get("gate")).status_code == 401
                c.headers["x-telegram-init-data"] = raw
                assert (await c.get("join")).json() == {"channels": []}
                assert (await c.post("join/check")).json() == {"ok": True, "channels": []}
                assert (await c.get("gate")).json() == {
                    "requirement": "phone_required",
                    "bot_username": "test_bot",
                }
                assert (await c.get("wallet/history")).json()["detail"] == "phone_required"
                assert (await c.get("services/groups")).status_code == 403
                assert (await c.post("me/alerts", json={"alerts_muted": True})).status_code == 403
                assert (await c.post("gate/terms", json={"version": 3})).status_code == 409
                assert (await c.post("gate/phone", json=contact(user + 1, "09121234567"))).status_code == 403
                assert (await c.post("gate/phone", json=contact(user, "+12025550123"))).status_code == 422
                terms = (await c.post("gate/phone", json=contact(user, "09121234567"))).json()
                assert terms["terms"]["version"] == 3 and "قوانین" in terms["terms"]["text"]
                assert (await c.post("gate/terms", json={"version": 2})).status_code == 409
                assert (await c.post("gate/terms", json={"version": 3})).json()["requirement"] is None
                assert (await c.get("gate")).json()["requirement"] is None
                assert (await c.get("wallet/history")).json() == {"items": []}
                assert (await c.get("services/groups")).json() == {"groups": []}
                assert (await c.get("wallet/history?before=invalid")).status_code == 422
                assert (await c.post("me/locale", json={"locale": "de"})).status_code == 400
                assert (await c.post("me/locale", json={"locale": "en"})).json() == {"locale": "en"}
                assert (await c.post("me/alerts", json={"alerts_muted": 1})).status_code == 422
                alerts = {"alerts_muted": True}
                marketing = {"marketing_opt_out": True}
                first = (await c.post("me/marketing", json=marketing)).json()
                assert first["changed_at"] and first["marketing_opt_out"]
                assert (await c.post("me/marketing", json=marketing)).json() == first
                assert (await c.post("me/alerts", json=alerts)).json() == alerts
                assert (await c.post("me/alerts", json=alerts)).json() == alerts
                assert (
                    await conn.execute(text("SELECT count(*) FROM audit_log WHERE actor_type='customer'"))
                ).scalar_one() == 2
                assert (await conn.execute(text("SELECT locale FROM customers"))).scalar_one() == "en"
                row = (await conn.execute(select(m.Customer.phone, m.Customer.terms_accepted_version))).one()
                assert tuple(row) == ("989121234567", 3)
                await conn.execute(text("UPDATE customers SET is_banned=true"))
                await conn.commit()
                assert (await c.get("gate")).status_code == 403
            print("Mini App join, signed phone, versioned terms, tenant account and ban checks passed")
        finally:
            if proc and proc.returncode is None:
                proc.terminate()
                await proc.wait()
            await conn.rollback()
            await conn.execute(text(f"DROP SCHEMA {schema} CASCADE"))
            await conn.commit()
    await engine.dispose()


if __name__ == "__main__":
    asyncio.run(main())
