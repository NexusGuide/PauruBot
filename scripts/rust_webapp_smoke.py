"""Exercise the development Mini App with synthetic identities, without Telegram calls."""

import asyncio
import hashlib
import json
import os
import secrets
import sys
import time
from datetime import UTC, datetime, timedelta
from urllib.parse import urlsplit
from uuid import uuid4

import httpx
from redis.asyncio import Redis
from sqlalchemy import select, text
from sqlalchemy.ext.asyncio import AsyncSession, create_async_engine

from paurubot.db import models as m
from paurubot.db.base import Base
from paurubot.security import secretbox
from paurubot.security.tokens import sign_init_data


def atlas_fixture(events):
    import threading
    from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

    class Atlas(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            if self.path == "/sendPhoto":
                data = self.rfile.read(int(self.headers["Content-Length"]))
                assert bytes.fromhex("ffd8ff") in data and b"test-private-metadata" not in data
                self.server.photos += 1
                body = json.dumps({"ok": True, "result": {"photo": [{"file_id": "fixture-photo"}]}}).encode()
                self.send_response(200)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                return
            assert self.headers["Authorization"] == "Bearer test-only-atlas"
            events.append((self.path, json.loads(self.rfile.read(int(self.headers["Content-Length"])))))
            out = (
                {"data": {"external_id": "local-501"}}
                if self.path.endswith("/orders")
                else {"Data": {"accepted": True}}
            )
            body = json.dumps(out).encode()
            self.send_response(200)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    server = ThreadingHTTPServer(("127.0.0.1", 0), Atlas)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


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
        events = []
        atlas = atlas_fixture(events)
        atlas.photos = 0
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
                PAURU_TEST_ATLAS_PORT=str(atlas.server_port),
                PAURU_TEST_TELEGRAM_PORT=str(atlas.server_port),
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
                async with AsyncSession(conn) as session:
                    cid = (await session.execute(select(m.Customer.id))).scalar_one()
                    session.add_all([m.Ticket(shop_id=1, customer_id=cid, subject=str(i)) for i in range(21)])
                    await session.flush()
                    session.add_all(
                        [
                            m.TicketMessage(ticket_id=1, author_type="staff", text="visible"),
                            m.TicketMessage(
                                ticket_id=1, author_type="staff", text="private", is_internal=True
                            ),
                        ]
                    )
                    await session.commit()
                await conn.commit()
                page = (await c.get("tickets?status=open&department_id=0")).json()
                assert len(page["items"]) == 20 and page["next_before"] == 2, page
                assert len((await c.get("tickets?before=2")).json()["items"]) == 1
                assert (await c.get("tickets?before=0")).status_code == 422
                assert (await c.get("tickets/999")).status_code == 404
                thread = (await c.get("tickets/1")).json()
                assert [v["text"] for v in thread["messages"]] == ["visible"], thread
                rating = "tickets/1/messages/1/reaction"
                assert (await c.put(rating, json={"reaction": "up"})).json()["reaction"] == "up"
                assert (await c.put(rating, json={"reaction": None})).json()["reaction"] is None
                hidden = "tickets/1/messages/2/reaction"
                assert (await c.put(hidden, json={"reaction": "down"})).status_code == 404
                closed = (await c.post("tickets/1/close")).json()
                assert closed["ticket"]["status"] == "closed"
                assert (await c.post("tickets/1/close")).json() == closed
                async with AsyncSession(conn) as session:
                    start = datetime.now(UTC) - timedelta(days=2)
                    for i, kind in enumerate(
                        ["operational", "operational", "marketing", "operational", "operational"]
                    ):
                        session.add(
                            m.Announcement(
                                shop_id=1,
                                request_key=str(uuid4()),
                                fingerprint="a" * 64,
                                title=str(i),
                                text="test",
                                kind=kind,
                                starts_at=start,
                                revoked_at=start if i == 3 else None,
                                expires_at=start + timedelta(days=1) if i == 4 else None,
                            )
                        )
                    session.add(
                        m.ShopSetting(
                            shop_id=1,
                            key="help_items",
                            value=[
                                {
                                    "title": "Test",
                                    "text": "FAQ",
                                    "url": "https://localhost",
                                    "file_id": "private",
                                }
                            ],
                        )
                    )
                    session.add(
                        m.ShopSetting(
                            shop_id=1,
                            key="download_apps",
                            value=[{"name": "App", "platform": "linux", "repo": "example/app"}],
                        )
                    )
                    session.add(
                        m.Panel(
                            shop_id=1,
                            name="Fake",
                            kind="pasarguard",
                            base_url="https://example.invalid",
                            username="test",
                            password_enc="test",
                        )
                    )
                    await session.flush()
                    session.add(m.Service(shop_id=1, customer_id=cid, panel_id=1, panel_username="sample"))
                    await session.commit()
                await conn.commit()
                help_page = (await c.get("help")).json()
                assert help_page["articles"] == [{"id": 0, "title": "Test", "text": "FAQ", "url": None}], (
                    help_page
                )
                assert help_page["apps"][0]["release_url"] == "https://github.com/example/app/releases"
                assert (await c.get("foxima/editor-overrides")).json() == {
                    "theme_icons": [],
                    "content_overrides": [],
                    "forced_miniapp_mode": False,
                }
                note = "foxima/services/1/note"
                assert (await c.get(note)).json() == {"service_id": 1, "note": ""}
                assert (await c.put(note, json={"note": "  یادداشت  "})).json()["previous_note"] == ""
                assert (await c.put(note, json={"note": "new"})).json()["previous_note"] == "یادداشت"
                assert (await c.put(note, json={"note": "a" * 501})).status_code == 422
                dispute = "foxima/services/1/dispute"
                report = {
                    "operators": ["همراه اول", "همراه اول"],
                    "province": "آذربایجان شرقی",
                    "message": "  قطع شده  ",
                }
                assert (await c.post(dispute, json=dict(report, operators=["invalid"]))).status_code == 422
                assert (await c.post(dispute, json=dict(report, province="invalid"))).status_code == 422
                result = (await c.post(dispute, json=report)).json()
                assert result == {"id": 1, "status": "open"}, result
                saved = (await conn.execute(text("SELECT operators,message FROM service_disputes"))).one()
                assert tuple(saved) == (["همراه اول"], "قطع شده")
                event = "foxima/telemetry"
                assert (await c.post(event, json={"detail": {"test": "آ" * 350}})).json()[
                    "detail"
                ] == "detail_too_large"
                assert (await c.post(event, json={"kind": "unknown"})).status_code == 422
                assert (await c.post(event, json={"action": " test ", "detail": {"count": 2}})).json() == {
                    "ok": True
                }
                assert (
                    await conn.execute(text("SELECT action FROM client_telemetry_events"))
                ).scalar_one() == "test"
                policy = (await c.get("wallet/transfer-policy")).json()
                assert (
                    policy["minimum"] == 10000
                    and policy["daily_maximum"] == 5000000
                    and not policy["enabled"]
                ), policy
                usage = "services/1/usage"
                assert (await c.get(usage + "?days=14")).status_code == 422
                assert (await c.get(usage)).json()["points"] == []
                async with AsyncSession(conn) as session:
                    when = datetime.now(UTC) - timedelta(hours=12)
                    for h, n, key in [(0, 1, "a"), (1, 2, "a"), (2, 1, "a"), (3, 3, "b"), (7, 4, "b")]:
                        at = when + timedelta(hours=h)
                        session.add(
                            m.ServiceUsage(
                                service_id=1,
                                bucket_at=at,
                                observed_at=at,
                                used_bytes=n,
                                period_key=key,
                                source="sync",
                            )
                        )
                    session.add(
                        m.WheelSpin(shop_id=1, customer_id=cid, label="volume", kind="volume", value=1)
                    )
                    await session.commit()
                await conn.execute(text("UPDATE services SET status='active',data_limit=1024 WHERE id=1"))
                await conn.commit()
                series = (await c.get(usage + "?days=30")).json()
                assert [v["break_before"] for v in series["points"]] == [False, False, True, True, True], (
                    series
                )
                assert series["last_observed_at"] == series["points"][-1]["at"]
                targets = "wheel/targets?spin_id=1"
                assert (await c.get(targets)).json() == {"ids": [1], "more": False}
                assert (await c.get(targets + "&after=1")).json()["ids"] == []
                cipher = secretbox._fernet(env["MASTER_KEY"].encode(), "stock")
                bundle = "PAURU-STOCK-V1\n" + json.dumps(
                    [{"text": "سلام"}, {"data": "AAEC", "filename": "تست.bin", "as_file": True}]
                )
                async with AsyncSession(conn) as session:
                    session.add(m.Plan(shop_id=1, title="Test"))
                    await session.flush()
                    for num, content in enumerate([bundle, "legacy", "reserved"]):
                        session.add(
                            m.StockItem(
                                shop_id=1,
                                plan_id=1,
                                customer_id=cid,
                                status="sold" if num != 2 else "reserved",
                                payload_enc=cipher.encrypt(content.encode()).decode(),
                                digest=hashlib.sha256(content.encode()).hexdigest(),
                                part_count=2 if num == 0 else 1,
                            )
                        )
                    await session.commit()
                await conn.commit()
                purchased = (await c.get("stock")).json()
                assert [v["id"] for v in purchased["items"]] == [2, 1], purchased
                assert (await c.get("stock/3")).status_code == 404
                assert (await c.get("stock/2")).json()["parts"][0]["text"] == "legacy"
                item = (await c.get("stock/1")).json()
                assert item["parts"][1]["file"] and "data" not in item["parts"][1]
                assert (await c.get("stock/1/files/0")).content == "سلام".encode()
                binary = await c.get("stock/1/files/1")
                assert binary.content == bytes([0, 1, 2])
                assert (
                    binary.headers["cache-control"] == "no-store"
                    and binary.headers["x-content-type-options"] == "nosniff"
                )
                assert binary.headers["content-disposition"].endswith("%D8%AA%D8%B3%D8%AA.bin")
                assert (await c.get("stock/1/files/2")).status_code == 404
                assert (await c.get("lottery")).json() == {"lottery": None}
                assert (await c.post("lottery/join")).status_code == 404
                await conn.execute(
                    m.Lottery.__table__.insert(),
                    {
                        "shop_id": 1,
                        "title": "Test",
                        "prize": "gold",
                        "starts_at": start,
                        "ends_at": datetime.now(UTC) + timedelta(days=1),
                    },
                )
                await conn.commit()
                first_join = (await c.post("lottery/join")).json()
                assert first_join == {"ok": True, "joined": True, "already_joined": False}, first_join
                assert (await c.post("lottery/join")).json()["already_joined"]
                lot = (await c.get("lottery")).json()["lottery"]
                assert lot["entrants"] == lot["my_points"] == lot["my_rank"] == 1
                assert lot["board"][0]["is_me"] and "***" in lot["board"][0]["name"]
                assert str(user) not in lot["board"][0]["name"] and lot["prizes"][0]["label"] == "gold"
                apply_path = "partner-apply"
                assert (await c.get(apply_path)).json() == {"application": None}
                application = {
                    "contact_info": " user ",
                    "channel_or_brand": " my brand ",
                    "expected_monthly_sales": "100",
                }
                assert (
                    await c.post(apply_path, json=dict(application, contact_info="  "))
                ).status_code == 409
                submitted = await c.post(apply_path, json=application)
                assert submitted.status_code == 201 and submitted.json()["status"] == "pending", (
                    submitted.text
                )
                assert (await c.post(apply_path, json=application)).json()[
                    "detail"
                ] == "application_already_open"
                state = (await c.get(apply_path)).json()["application"]
                assert state["contact_info"] == "user" and not state["can_submit_token"]
                progress_key = uuid4().hex
                progress_path = "partner-install/" + progress_key
                assert (await c.get(progress_path)).status_code == 404
                async with Redis.from_url(os.environ["REDIS_URL"]) as kv:
                    await kv.set(
                        "install:" + progress_key,
                        json.dumps({"owner": f"customer:{cid}", "percent": 40}),
                        ex=120,
                    )
                assert (await c.get(progress_path)).json()["percent"] == 40
                pending = []
                for name in ["card", "stars", "hosted", "crypto", "uncertain", "expired"]:
                    checkout = {"provider_ref": "ref", "redirect_url": "https://pay.example.org/saved"}
                    if name == "card":
                        checkout["instructions"] = {
                            "accounts": [{"number": "0000", "holder": "test", "secret": "private-field"}]
                        }
                    if name == "crypto":
                        checkout["instructions"] = {
                            "network": "example",
                            "amount": "2",
                            "address": "placeholder",
                            "label": "Test",
                        }
                    meta = {"checkout_intent_v1": {"request": {"provider": name}, "checkout": checkout}}
                    if name == "uncertain":
                        meta["order_attempt_v1"] = {"state": "uncertain"}
                    pending.append(
                        {
                            "shop_id": 1,
                            "customer_id": cid,
                            "purpose": "topup",
                            "provider": name,
                            "idempotency_key": str(uuid4()),
                            "status": "pending",
                            "amount": 100,
                            "provider_ref": "ref",
                            "meta": meta,
                            "expires_at": start if name == "expired" else None,
                        }
                    )
                await conn.execute(m.Payment.__table__.insert(), pending)
                await conn.commit()
                inbox = (await c.get("payments")).json()
                assert [v["action"] for v in inbox["items"]] == [
                    "status",
                    "review",
                    "resume",
                    "resume",
                    "status",
                    "resume",
                ], inbox
                assert len((await c.get("payments?before=3")).json()["items"]) == 2
                assert (await c.get("payments?before=0")).status_code == 422
                status = (await c.get("payments/1")).json()
                assert not status["fulfilled"] and "snapshot" not in status
                saved = await c.get("payments/1/resume")
                assert (
                    "private-field" not in saved.text
                    and saved.json()["payment"]["accounts"][0]["number"] == "0000"
                )
                for pid in (2, 5, 6):
                    assert (await c.get(f"payments/{pid}/resume")).status_code == 409
                assert (await c.get("payments/3/resume")).json()["payment"][
                    "redirect_url"
                ] == "https://pay.example.org/saved"
                assert (await c.get("payments/4/resume")).json()["payment"]["crypto"]["amount"] == "2"
                assert (await conn.execute(text("SELECT count(*) FROM payments"))).scalar_one() == 6
                first_page = (await c.get("announcements?limit=1")).json()
                assert first_page["next_before"] == 2, first_page
                assert (await c.get("announcements?before=2")).json()["items"][0]["id"] == 1
                for unavailable in [3, 4, 5]:
                    assert (
                        await c.post(f"announcements/{unavailable}/state", json={"action": "read"})
                    ).status_code == 404
                mark = "announcements/2/state"
                seen = (await c.post(mark, json={"action": "seen"})).json()["item"]
                read = (await c.post(mark, json={"action": "read"})).json()["item"]
                assert read["seen_at"] == seen["seen_at"] and read["read_at"] and seen["read_at"] is None
                assert (await c.post(mark, json={"action": "seen"})).json()["item"] == read
                assert [v["id"] for v in (await c.get("announcements?unread=true")).json()["items"]] == [1]
                other = sign_init_data({"auth_date": now, "user": json.dumps({"id": user + 1})}, token)
                c.headers["x-telegram-init-data"] = other
                assert (await c.post("gate/phone", json=contact(user + 1, "09121234568"))).is_success
                assert (await c.post("gate/terms", json={"version": 3})).is_success
                assert (await c.post(dispute, json=report)).status_code == 404
                assert (await c.get(apply_path)).json() == {"application": None}
                assert (await c.get(progress_path)).status_code == 404
                assert (await c.get("payments")).json()["items"] == []
                assert (await c.get("payments/1")).status_code == 404
                assert (await c.get("payments/1/resume")).status_code == 404
                from paurubot.api.routes.webapp_receipts import receipt_view

                assert (await c.get("payments/1/receipt-state")).status_code == 404
                assert (await c.get("receipts")).json()["items"] == []
                customer_two = (
                    await conn.execute(select(m.Customer.id).where(m.Customer.telegram_id == user + 1))
                ).scalar_one()
                async with AsyncSession(conn) as session:
                    changed = m.Payment(
                        shop_id=1,
                        customer_id=customer_two,
                        purpose="topup",
                        provider="card",
                        idempotency_key=str(uuid4()),
                        status="pending",
                        amount=2500,
                        expires_at=datetime.now(UTC) + timedelta(days=1),
                        meta={
                            "fix_requests": [
                                {
                                    "kind": "amount",
                                    "note": "اصلاح مبلغ 🧾",
                                    "at": datetime.now(UTC).isoformat(),
                                    "by": 1234,
                                    "receipt_file_id": "hidden",
                                }
                            ]
                        },
                    )
                    session.add(changed)
                    await session.flush()
                    payment_id = changed.id
                    await session.refresh(changed)
                    expected_receipt = receipt_view(changed)
                    await session.commit()
                await conn.commit()
                receipt_path = f"payments/{payment_id}/receipt-state"
                receipt = (await c.get(receipt_path)).json()
                assert receipt == expected_receipt, (receipt, expected_receipt)
                upload = f"payments/{payment_id}/receipt-upload"
                legacy = f"payments/{payment_id}/receipt"
                invalid = {"file": ("test.jpg", b"not an image", "image/jpeg")}
                revision = {"expected_revision": receipt["revision"]}
                assert (await c.post(upload, files=invalid)).status_code == 422
                assert (await c.post(legacy, files=invalid)).json()["detail"] == "receipt_revision_required"
                assert (await c.post(upload, files=invalid, data={"expected_revision": "0" * 64})).json()[
                    "detail"
                ] == "receipt_state_changed"
                assert (await c.post(upload, files=invalid, data=revision)).json()[
                    "detail"
                ] == "receipt_invalid_image"
                assert (await c.post(legacy, files=invalid, data=revision)).json()[
                    "detail"
                ] == "receipt_invalid_image"
                assert (
                    await c.post(
                        upload, files={"file": ("big.jpg", b"x" * (8 * 1024 * 1024 + 1))}, data=revision
                    )
                ).status_code == 413
                assert (await c.get(receipt_path)).json() == receipt
                assert (await c.get("receipts")).json() == {"items": [receipt], "next_before": None}
                assert (await c.get(f"receipts?before={payment_id}")).json()["items"] == []
                await conn.execute(
                    text("UPDATE payments SET status='verifying' WHERE id=:pid"), {"pid": payment_id}
                )
                await conn.commit()
                reviewed = (await c.get(receipt_path)).json()
                assert reviewed["phase"] == "under_review"
                assert (
                    await c.post(upload, files=invalid, data={"expected_revision": reviewed["revision"]})
                ).json()["detail"] == "payment_not_waiting"
                await conn.execute(
                    m.Order.__table__.insert(),
                    [
                        {
                            "shop_id": 1,
                            "customer_id": customer_two,
                            "status": status,
                            "kind": "purchase",
                            "params": {"surprise": True, "days": 30, "internal": "hidden"},
                        }
                        for status in ("pending", "paid")
                    ],
                )
                await conn.commit()
                order = (await c.get("orders/1")).json()["order"]
                assert order["params"] == {"days": 30} and order["surprise"]
                assert (await c.post("orders/1/cancel")).is_success
                assert (await c.post("orders/1/cancel")).is_success
                assert (await c.get("orders/1")).json()["order"]["status"] == "canceled"
                assert (await c.post("orders/2/cancel")).is_success
                assert (await c.get("orders/2")).json()["order"]["status"] == "paid"
                assert (await c.post("orders/999/cancel")).status_code == 404
                other_lot = (await c.get("lottery")).json()["lottery"]
                assert not other_lot["joined"] and not other_lot["board"][0]["is_me"]
                await conn.execute(text("UPDATE lotteries SET mode='points',points_per=1000"))
                await conn.commit()
                assert (await c.post("lottery/join")).status_code == 409
                assert (await c.get("lottery")).json()["lottery"]["entrants"] == 0
                assert (await c.get("stock")).json()["items"] == []
                assert (await c.get("stock/1/files/1")).status_code == 404
                assert (await c.get(usage)).status_code == 404
                assert (await c.get(targets)).json()["ids"] == []
                assert (await c.get(note)).status_code == 404
                assert (await c.put(note, json={"note": "other"})).status_code == 404
                assert [v["id"] for v in (await c.get("announcements?unread=true")).json()["items"]] == [
                    3,
                    2,
                    1,
                ]
                assert (await c.get("tickets")).json()["items"] == []
                assert (await c.get("tickets/1")).status_code == 404
                assert (await c.post("tickets/2/close")).status_code == 404
                assert (await c.put(rating, json={"reaction": "up"})).status_code == 404
                from paurubot.api.routes.webapp import service_view
                from paurubot.core.settings import defaults

                assert (await c.get("services/1/links")).status_code == 404
                assert (await c.get("services/1/devices")).status_code == 404
                assert (await c.post("services/1/revoke")).status_code == 404
                assert (await c.get("services/1?refresh=true")).status_code == 404
                assert (await c.post("services/1/rename", json={"label": "foreign"})).status_code == 404
                assert (
                    await c.post("services/1/volume-alert", json={"alerts_muted": True})
                ).status_code == 404
                async with AsyncSession(conn) as session:
                    for idx, kind in enumerate(
                        [
                            "pasarguard",
                            "marzban",
                            "sui",
                            "wgdashboard",
                            "mikrotik",
                            "ibsng",
                            "rebecca",
                            "xui",
                            "guard",
                        ]
                    ):
                        panel = m.Panel(
                            shop_id=1,
                            name=kind,
                            kind=kind,
                            base_url="https://example.invalid",
                            username="test",
                            password_enc="test",
                            national_mode=kind == "guard",
                        )
                        session.add(panel)
                        await session.flush()
                        session.add(
                            m.Service(
                                shop_id=1,
                                customer_id=customer_two,
                                panel_id=panel.id,
                                panel_username="sample" + str(idx),
                                status="active",
                                sub_token=uuid4().hex,
                                panel_data={"password": "fixture"},
                                alerts_sent={"previous": True},
                            )
                        )
                    await session.commit()
                await conn.commit()
                async with AsyncSession(conn) as session:
                    owned = (
                        await session.scalars(
                            select(m.Service)
                            .where(m.Service.customer_id == customer_two)
                            .order_by(m.Service.id.desc())
                        )
                    ).all()
                    expected = [service_view(v, defaults()) for v in owned]
                await conn.commit()
                actual = (await c.get("services")).json()
                assert "items" in actual, actual
                assert len(actual["items"]) == len(expected)
                for observed, reference in zip(actual["items"], expected, strict=True):
                    assert observed == reference, {
                        k for k in observed.keys() | reference.keys() if observed.get(k) != reference.get(k)
                    }
                first = (await c.get("services?limit=2&status=active&group=0")).json()
                assert len(first["items"]) == 2 and first["next_before"] == first["items"][1]["id"]
                assert (await c.get("services?status=deleted")).status_code == 422
                assert (await c.post("services/2/rename", json={"label": "  test%  "})).json()["service"][
                    "label"
                ] == "test%"
                assert len((await c.get("services", params={"q": "%"})).json()["items"]) == 1
                for flag in [True, False]:
                    assert (await c.post("services/2/volume-alert", json={"alerts_muted": flag})).json()[
                        "service"
                    ]["volume_muted"] == flag
                assert (
                    await conn.execute(text("SELECT alerts_sent FROM services WHERE id=2"))
                ).scalar_one() == {"previous": True}
                for route in ("move", "cancel"):
                    assert (await c.get(f"services/1/{route}")).status_code == 404
                assert (await c.get("services/2/cancel")).status_code == 409
                async with AsyncSession(conn) as session:
                    for key, value in {
                        "self_delete_enabled": True,
                        "self_delete_require_approval": True,
                        "move_price": 300,
                    }.items():
                        session.add(m.ShopSetting(shop_id=1, key=key, value=value))
                    session.add(
                        m.Order(
                            id=90001,
                            shop_id=1,
                            customer_id=customer_two,
                            service_id=2,
                            kind="renew",
                            status="completed",
                            amount=10000,
                        )
                    )
                    session.add(m.CancellationRequest(shop_id=1, customer_id=customer_two, service_id=2))
                    session.add_all([m.Location(id=i, shop_id=1, title=f"site{i}") for i in range(901, 905)])
                    await session.flush()
                    await session.execute(
                        text("UPDATE services SET data_limit=1000,used_bytes=250 WHERE id=2")
                    )
                    await session.execute(
                        text("UPDATE panels SET location_id=899+id WHERE id BETWEEN 2 AND 5")
                    )
                    await session.execute(text("UPDATE panels SET capacity=1 WHERE id=4"))
                    await session.execute(
                        m.Panel.__table__.update()
                        .where(m.Panel.id == 5)
                        .values(stats={"admin": {"max_users": 1, "users": 1}})
                    )
                    await session.commit()
                await conn.commit()
                quote = await c.get("services/2/cancel")
                assert quote.json() == {"refund": 6000, "requires_approval": True, "pending": True}, (
                    quote.text
                )
                move = await c.get("services/2/move")
                assert move.json() == {
                    "price": 300,
                    "targets": [{"location_id": 902, "title": "site902", "flag": None}],
                }, move.text
                await conn.execute(text("DELETE FROM orders WHERE id=90001"))
                await conn.execute(text("DELETE FROM cancellation_requests WHERE service_id=2"))
                await conn.commit()
                assert (await c.get("services/2/cancel")).json() == {
                    "refund": 0,
                    "requires_approval": True,
                    "pending": False,
                }
                opening = {"subject": "پیگیری", "text": "سلام", "request_key": "test-key-1234567"}
                assert (await c.post("tickets", json=dict(opening, service_id=999))).status_code == 404
                assert (await c.post("tickets", json=dict(opening, department_id=999))).status_code == 400
                created = (await c.post("tickets", json=opening)).json()
                assert "ticket" in created, created
                tid = created["ticket"]["id"]
                assert (await c.post("tickets", json=opening)).json() == created
                assert (await c.post("tickets", json=dict(opening, text="different"))).status_code == 409
                expected = dict(subject="پیگیری", text="سلام", department_id=None, service_id=None)
                digest = hashlib.sha256(
                    json.dumps(expected, sort_keys=True, ensure_ascii=False).encode()
                ).hexdigest()
                assert (
                    await conn.execute(text("SELECT request_hash FROM tickets WHERE id=:id"), {"id": tid})
                ).scalar_one() == digest
                reply = {"text": "پاسخ", "request_key": "test-key-7654321"}
                path = f"tickets/{tid}/reply"
                answer = (await c.post(path, json=reply)).json()
                assert "ticket" in answer, answer
                assert (await c.post(path, json=reply)).json() == answer
                assert (await c.post(path, json=dict(reply, text="different"))).status_code == 409
                assert len((await c.get(f"tickets/{tid}")).json()["messages"]) == 2
                assert (await c.post(f"tickets/{tid}/close")).is_success
                assert (await c.post(path, json={"text": "closed"})).json()["detail"] == "ticket_closed"
                assert (
                    await conn.execute(text("SELECT count(*) FROM jobs WHERE kind='ticket_new_message'"))
                ).scalar_one() == 2
                await conn.execute(
                    m.ShopSetting.__table__.insert(),
                    [
                        {"shop_id": 1, "key": "ticket_reopen_days", "value": 2},
                        {"shop_id": 1, "key": "ticket_message_limit", "value": 3},
                        {"shop_id": 1, "key": "ticket_open_limit", "value": 1},
                    ],
                )
                await conn.commit()
                reopened = (await c.post(path, json={"text": "reopen"})).json()
                assert reopened["ticket"]["status"] == "open", reopened
                assert (await c.post(path, json={"text": "limited"})).json()[
                    "detail"
                ] == "ticket_rate_limited"
                assert (await c.post(path, json=reply)).is_success
                assert (await c.post("tickets", json=opening)).is_success
                await conn.execute(text("DELETE FROM shop_settings WHERE key='ticket_message_limit'"))
                await conn.commit()
                assert (await c.post("tickets", json=dict(opening, request_key=None))).json()[
                    "detail"
                ] == "ticket_limit"
                upload = f"tickets/{tid}/attachments"
                meta = {"x-ticket-request-key": uuid4().hex, "content-type": "text/plain; charset=utf-8"}
                data = "\ufeffمتن تست".encode()
                assert (await c.post(upload, content=b"no key")).status_code == 422
                assert (await c.post(upload, headers=meta, content=b"<SVG>")).status_code == 415
                assert (await c.post(upload, headers=meta, content=b"\x00")).status_code == 415
                result = await c.post(upload, headers=meta, content=data)
                assert result.status_code == 200, result.text[:180]
                mid = result.json()["message_id"]
                assert (await c.post(upload, headers=meta, content=data)).json() == result.json()
                assert (await c.post(upload, headers=meta, content=b"different")).status_code == 409
                path = f"tickets/{tid}/messages/{mid}/attachment"
                attached = await c.get(path)
                assert attached.content == "متن تست".encode()
                assert attached.headers["x-content-type-options"] == "nosniff"
                assert "sandbox" in attached.headers["content-security-policy"]
                assert "attachment.txt" in attached.headers["content-disposition"]
                fingerprint = hashlib.sha256(
                    json.dumps(
                        {"file": hashlib.sha256(data).hexdigest(), "mime": "text/plain"}, sort_keys=True
                    ).encode()
                ).hexdigest()
                assert (
                    await conn.scalar(
                        text("SELECT request_hash FROM ticket_messages WHERE id=:mid"), {"mid": mid}
                    )
                    == fingerprint
                )
                assert (
                    await conn.scalar(
                        text(
                            "SELECT count(*) FROM jobs WHERE kind='ticket_new_message' AND (payload->>'message_id')::bigint=:mid"
                        ),
                        {"mid": mid},
                    )
                    == 1
                )
                await conn.execute(
                    text(
                        "UPDATE ticket_messages SET attachment_expired=true,attachment_data=NULL WHERE id=:mid"
                    ),
                    {"mid": mid},
                )
                await conn.commit()
                assert (await c.get(path)).status_code == 410
                assert (await c.post(upload, headers=meta, content=data)).json() == result.json()
                from io import BytesIO

                from PIL import Image

                sample = BytesIO()
                Image.new("RGB", (5, 5), "red").save(sample, "PNG")
                media = {"x-ticket-request-key": uuid4().hex, "content-type": "image/png"}
                image = await c.post(upload, headers=media, content=sample.getvalue() + b"trailing metadata")
                assert image.status_code == 200, image.text[:100]
                image_path = f"tickets/{tid}/messages/{image.json()['message_id']}/attachment"
                downloaded = await c.get(image_path)
                assert (
                    downloaded.content.startswith(b"\x89PNG")
                    and b"trailing metadata" not in downloaded.content
                )
                c.headers["x-telegram-init-data"] = raw
                assert (await c.get(image_path)).status_code == 404
                assert (await c.post(upload, headers=meta, content=data)).status_code == 404
                assert (await c.get("own/admins")).status_code == 403
                child_token = "0:local-fixture"
                child_cipher = secretbox._fernet(env["MASTER_KEY"].encode(), "bot-token")
                async with AsyncSession(conn) as session:
                    child = m.Shop(
                        parent_id=1,
                        title="Child",
                        bot_username="child_bot",
                        own_mode="partner_panels",
                        own_owner_customer_id=cid,
                        bot_token_enc=child_cipher.encrypt(child_token.encode()).decode(),
                    )
                    session.add(child)
                    await session.flush()
                    session.add(
                        m.Staff(shop_id=child.id, telegram_id=user, role="merchant", display_name="Merchant")
                    )
                    await session.commit()
                await conn.commit()

                # Start the merchant scenarios in a separate window for the random test identity.
                async with Redis.from_url(os.environ["REDIS_URL"]) as kv:
                    await kv.delete(f"rl:webapp:{user}")

                def child_data(uid):
                    return sign_init_data({"auth_date": now, "user": json.dumps({"id": uid})}, child_token)

                c.headers["x-telegram-init-data"] = child_data(user)
                assert (await c.get(apply_path)).json()["detail"] == "main_shop_only"
                admins = (await c.get("own/admins")).json()
                assert admins["admins"][0]["name"] == "Merchant" and not admins["can_edit"], admins
                assert (await c.get("own/channels")).json() == {"channels": [], "limit": 5}
                await conn.execute(
                    m.ForcedChannel.__table__.insert(),
                    [
                        {
                            "shop_id": s,
                            "chat_id": "-100123",
                            "title": "Test",
                            "url": "https://t.me/test",
                            "is_active": False,
                        }
                        for s in [1, 2]
                    ],
                )
                await conn.execute(
                    m.ShopSetting.__table__.insert(),
                    {"shop_id": 1, "key": "child_bot_default_features", "value": {"forced_join": False}},
                )
                await conn.commit()
                channel = "own/channels/2"
                assert (await c.post("own/channels", json={"channel": "  "})).status_code == 403
                assert (await c.put(channel, json={"is_active": True})).status_code == 403
                assert (await c.delete("own/channels/1")).status_code == 404
                await conn.execute(
                    m.ShopSetting.__table__.insert(),
                    {"shop_id": 2, "key": "child_bot_features", "value": {"forced_join": True}},
                )
                await conn.commit()
                assert (await c.post("own/channels", json={"channel": "  "})).status_code == 422
                updated = (await c.put(channel, json={"is_active": True})).json()
                assert updated["channel"]["is_active"], updated
                assert (await c.delete(channel)).json() == {"deleted": True}
                assert (await c.get("own/channels")).json()["channels"] == []
                actions = (
                    (
                        await conn.execute(
                            text(
                                "SELECT action FROM audit_log WHERE entity='channel' AND shop_id=2 ORDER BY id"
                            )
                        )
                    )
                    .scalars()
                    .all()
                )
                assert actions == ["own.channel.set", "own.channel.remove"]
                admins_url = "own/admins"
                extra = {"telegram_id": user + 1}
                assert (await c.post(admins_url, json=extra)).status_code == 403
                panel_key = secretbox._fernet(env["MASTER_KEY"].encode(), "panel")
                password = secrets.token_urlsafe(24)
                await conn.execute(
                    m.ShopSetting.__table__.insert(),
                    {"key": "panel_accounts_enabled", "shop_id": 1, "value": True},
                )
                await conn.execute(
                    m.AccountPlan.__table__.insert(),
                    {
                        "shop_id": 1,
                        "panel_id": 1,
                        "role_id": 1,
                        "title": "Basic",
                        "gb_min": 3,
                        "gb_max": 12,
                        "renew_packages_enabled": True,
                        "renew_packages": [{"days": 5, "gb": 10, "price": 25000}],
                    },
                )
                await conn.execute(
                    m.PanelAccount.__table__.insert(),
                    {
                        "shop_id": 1,
                        "customer_id": cid,
                        "panel_id": 1,
                        "username": "admin",
                        "password_enc": panel_key.encrypt(password.encode()).decode(),
                        "plan_id": 1,
                    },
                )
                await conn.execute(text("UPDATE shops SET own_account_id=1,own_mode='own_panel' WHERE id=2"))
                await conn.commit()
                assert (await c.get("accounts/1/login")).status_code == 404
                c.headers["x-telegram-init-data"] = other
                assert (await c.get("accounts/1/login")).status_code == 404
                assert (await c.get("accounts/1")).status_code == 404
                assert (await c.post("accounts/1/auto-renew", json={"enabled": False})).status_code == 404
                c.headers["x-telegram-init-data"] = raw
                plans = (await c.get("account-plans")).json()
                assert plans["available"] and plans["plans"][0]["title"] == "Basic", plans
                accounts = (await c.get("accounts")).json()
                assert accounts["available"] and len(accounts["items"]) == 1, accounts
                detail = (await c.get("accounts/1")).json()
                assert detail["account"] == accounts["items"][0]
                assert detail["limits"] == {"gb": [3, 12], "days": [1, 365]}
                assert detail["account"]["auto_renew"]["choices"] == [{"package": 0}]
                assert password not in json.dumps(detail)
                credentials = await c.get("accounts/1/login")
                assert (
                    credentials.headers["cache-control"] == "no-store"
                    and credentials.json()["password"] == password
                )
                auto = "accounts/1/auto-renew"
                assert (await c.post(auto, json={"enabled": True})).status_code == 400
                assert (await c.post(auto, json={"enabled": True, "package": 0})).json()["account"][
                    "auto_renew"
                ]["on"]
                assert (await c.get("accounts/1")).json()["account"]["auto_renew"]["choice"] == {"package": 0}
                assert not (await c.post(auto, json={"enabled": False})).json()["account"]["auto_renew"]["on"]
                c.headers["x-telegram-init-data"] = child_data(user)
                added = (await c.post(admins_url, json=extra)).json()
                assert added["can_edit"] and len(added["admins"]) == 2, added
                assert (await c.post(admins_url, json=extra)).status_code == 409
                assert (await c.delete(f"own/admins/{user}")).status_code == 422
                c.headers["x-telegram-init-data"] = child_data(user + 1)
                assert not (await c.get(admins_url)).json()["can_edit"]
                assert (await c.post(admins_url, json={"telegram_id": user + 2})).status_code == 403
                c.headers["x-telegram-init-data"] = child_data(user)
                for n in (2, 3):
                    assert (await c.post(admins_url, json={"telegram_id": user + n})).is_success
                assert (await c.post(admins_url, json={"telegram_id": user + 4})).json()[
                    "detail"
                ] == "own_admin_limit"
                removed = await c.delete(f"own/admins/{user + 1}")
                assert removed.is_success
                assert (await c.delete(f"own/admins/{user + 1}")).status_code == 404
                assert (await c.post(admins_url, json=extra)).is_success
                assert (await c.delete(f"own/admins/{user + 1}")).is_success
                versions = (
                    await conn.execute(
                        text(
                            "SELECT is_active,session_version FROM staff WHERE telegram_id=:uid AND shop_id=2"
                        ),
                        {"uid": user + 1},
                    )
                ).one()
                assert tuple(versions) == (False, 4)
                c.headers["x-telegram-init-data"] = child_data(user + 2)
                assert (await c.get("orders/1")).status_code == 404
                assert (await c.post("orders/2/cancel")).status_code == 404
                payment_path = "own/payment"
                assert (await c.get(payment_path)).json() == {"card": None, "order_expire_minutes": 60}
                setting = {
                    "number": "۴۱۱۱-۱۱۱۱-۱۱۱۱-۱۱۱۱",
                    "holder": "Test Owner",
                    "order_expire_minutes": 120,
                }
                assert (await c.put(payment_path, json=dict(setting, number="1234"))).status_code == 422
                saved_card = await c.put(payment_path, json=setting)
                assert saved_card.status_code == 200, saved_card.status_code
                assert (await c.get(payment_path)).json() == saved_card.json()
                audit = (
                    await conn.execute(
                        text("SELECT after FROM audit_log WHERE action='own.payment' AND shop_id=2")
                    )
                ).scalar_one()
                assert audit == {"card": "*1111", "order_expire_minutes": 120}
                assert (
                    await conn.execute(
                        text("SELECT value FROM shop_settings WHERE shop_id=2 AND key='card_auto_approve'")
                    )
                ).scalar_one() is False
                await conn.execute(
                    m.Plan.__table__.insert(), [{"shop_id": 2, "title": name} for name in ("Unused", "Sold")]
                )
                merchant_id = (
                    await conn.execute(
                        select(m.Customer.id).where(
                            m.Customer.shop_id == 2, m.Customer.telegram_id == user + 2
                        )
                    )
                ).scalar_one()
                await conn.execute(
                    m.Order.__table__.insert(),
                    {"shop_id": 2, "customer_id": merchant_id, "plan_id": 3, "kind": "purchase"},
                )
                await conn.commit()
                assert (await c.get("own/plans")).status_code == 409
                assert (await c.delete("own/plans/1")).status_code == 404
                assert (await c.delete("own/plans/2")).json() == {"deleted": True}
                archived = (await c.delete("own/plans/3")).json()
                assert not archived["deleted"] and not archived["plan"]["is_active"]
                await conn.execute(text("UPDATE shops SET own_mode='partner_panels' WHERE id=2"))
                await conn.commit()
                assert (await c.put(payment_path, json=setting)).status_code == 403
                features = "own/features"
                rules = {
                    "trial": {"enabled": True, "days": 7, "gb": 10, "daily_quota": 15},
                    "renew": {"enabled": True, "carry": True},
                    "extra_gb": {"enabled": True, "price": 3000, "min": 5, "max": 30},
                    "extra_days": {"enabled": False, "price": 0},
                }
                assert (await c.put(features, json=rules)).status_code == 409
                await conn.execute(
                    m.Panel.__table__.insert(),
                    {
                        "shop_id": 2,
                        "name": "child",
                        "kind": "pasarguard",
                        "base_url": "https://example.invalid",
                        "username": "child",
                        "password_enc": "unused",
                        "options": {"existing": True},
                    },
                )
                await conn.commit()
                overview = (await c.get("own")).json()
                assert overview["plans"] == {"total": 1, "active": 0} and overview["partner"] is None
                assert "password_enc" not in str(overview)
                merchant_plans = (await c.get("own/plans")).json()
                assert [p["id"] for p in merchant_plans["items"]] == [3]
                assert merchant_plans["items"][0]["sold"] == 0
                assert not merchant_plans["groups_ok"] and merchant_plans["groups"] == []
                listing = {"title": " Test plan ", "price": 8000, "data_gb": 2, "days": 7}
                assert (await c.put("own/plans/1", json=listing)).status_code == 404
                assert (await c.post("own/plans", json=dict(listing, days=-1))).status_code == 422
                made = await c.post("own/plans", json=listing)
                assert made.is_success, made.text
                created_plan = made.json()["plan"]
                assert created_plan["title"] == "Test plan" and created_plan["group_ids"] == []
                own_path = f"own/plans/{created_plan['id']}"
                changed = await c.put(own_path, json=dict(listing, renewable=False))
                assert changed.json()["plan"]["renewable"] is False
                invalid = dict(rules, extra_gb=dict(rules["extra_gb"], min=40))
                assert (await c.put(features, json=invalid)).json()["detail"] == "own_extra_range"
                updated = (await c.put(features, json=rules)).json()
                assert updated["features"]["extra_gb"]["bounds"] == [5, 30], updated
                assert (await conn.execute(text("SELECT options FROM panels WHERE shop_id=2"))).scalar_one()[
                    "existing"
                ]
                from paurubot.db.models.partner import PartnerBotConfig

                await conn.execute(
                    PartnerBotConfig.__table__.insert(),
                    {
                        "shop_id": 2,
                        "parent_shop_id": 1,
                        "customer_id": cid,
                        "allow_trials": True,
                        "trial_max_gb": 2,
                        "trial_max_days": 1,
                        "trial_max_daily": 4,
                        "min_price_per_gb": 4000,
                    },
                )
                await conn.commit()
                from paurubot.db.models.partner import PartnerPanelBinding

                assert (await c.post("own/plans", json=listing)).status_code == 409
                await conn.execute(
                    PartnerPanelBinding.__table__.insert(),
                    {
                        "shop_id": 2,
                        "parent_panel_id": 1,
                        "child_panel_id": created_plan["panel_id"],
                        "allowed_group_ids": ["12"],
                    },
                )
                await conn.commit()
                partner_view = (await c.get("own")).json()["partner"]
                assert partner_view["summary"]["earned_share"] == 0
                assert partner_view["panels"][0]["min_price_per_gb"] == 4000
                assert "panel_admin_username" not in str(partner_view)
                low = await c.put(own_path, json=dict(listing, price=7999))
                assert low.status_code == 422 and low.json()["detail"]["floor"] == 8000
                denied = await c.put(own_path, json=dict(listing, group_ids=["13"]))
                assert denied.status_code == 422 and denied.json()["detail"]["disallowed"] == ["13"]
                saved = await c.put(own_path, json=dict(listing, panel_id=1))
                assert saved.json()["plan"]["group_ids"] == ["12"], saved.text
                assert (await c.delete(own_path)).json() == {"deleted": True}
                refused = await c.put(features, json=rules)
                assert refused.status_code == 422 and refused.json()["detail"]["floor"] == 4000
                rules["extra_gb"]["price"] = 4500
                clamped = (await c.put(features, json=rules)).json()["features"]["trial"]
                assert clamped == {"enabled": True, "days": 1, "gb": 2, "daily_quota": 4}
                payouts = "own/payout-requests"
                assert (await c.get(payouts)).status_code == 403
                c.headers["x-telegram-init-data"] = child_data(user)
                from paurubot.db.models.partner import PartnerOrderLedger

                oid = (
                    await conn.execute(text("SELECT id FROM orders WHERE shop_id=2 AND plan_id=3"))
                ).scalar_one()
                await conn.execute(
                    PartnerOrderLedger.__table__.insert(),
                    {
                        "shop_id": 2,
                        "parent_shop_id": 1,
                        "order_id": oid,
                        "partner_share": 1000,
                        "sale_amount": 2000,
                    },
                )
                await conn.execute(
                    text("UPDATE partner_bot_configs SET min_payout_amount=100 WHERE shop_id=2")
                )
                await conn.commit()
                below = await c.post(payouts, json={"amount": 99})
                assert below.json() == {"detail": {"error": "payout_below_minimum", "min_amount": 100}}, (
                    below.text
                )
                assert (await c.post(payouts, json={"amount": 500})).json()["detail"][
                    "error"
                ] == "payout_destination_required"
                saved = await c.put("own/payout-destination", json={"value": " 1234 ", "holder": " Sample "})
                assert saved.json()["payout_destination"] == {
                    "method": "card",
                    "value": "1234",
                    "holder": "Sample",
                }, saved.text
                attempts = await asyncio.gather(*(c.post(payouts, json={"amount": 750}) for _ in range(2)))
                assert sorted(a.status_code for a in attempts) == [201, 422], [a.text for a in attempts]
                assert next(a.json() for a in attempts if a.status_code == 422)["detail"]["available"] == 250
                history = (await c.get(payouts)).json()
                assert len(history["items"]) == 1 and history["items"][0]["destination"] == "1234"
                assert history["summary"]["remaining_payable"] == 1000
                c.headers["x-telegram-init-data"] = child_data(user + 2)
                cards_path = "cards/verification"
                assert not (await c.get(cards_path)).json()["enabled"]
                await conn.execute(
                    m.ShopSetting.__table__.insert(),
                    [
                        {"shop_id": 2, "key": "card_verify_enabled", "value": True},
                        {"shop_id": 2, "key": "card_verify_min_amount", "value": 123},
                    ],
                )
                await conn.commit()
                assert (await c.get(cards_path)).json()["can_submit"]
                import base64 as card64
                import io as card_io

                from PIL import Image as CardImage
                from PIL import PngImagePlugin

                source = card_io.BytesIO()
                metadata = PngImagePlugin.PngInfo()
                metadata.add_text("secret", "test-private-metadata")
                CardImage.new("RGBA", (36, 20), (0, 128, 255, 90)).save(source, "PNG", pnginfo=metadata)
                proof = dict(
                    number="۴۱۱۱-۱۱۱۱-۱۱۱۱-۱۱۱۱",
                    intent_key=uuid4().hex,
                    image=card64.b64encode(source.getvalue()).decode(),
                )
                assert (await c.post(cards_path, json=dict(proof, number="1234"))).status_code == 422
                assert (await c.post(cards_path, json=dict(proof, image="Zm9v"))).status_code == 422
                attempts = await asyncio.gather(*(c.post(cards_path, json=proof) for _ in range(2)))
                assert all(a.is_success for a in attempts), [a.text for a in attempts]
                assert atlas.photos == 1 and attempts[0].json() == attempts[1].json()
                card = attempts[0].json()["card"]
                assert card["masked"] == "4111-11**-****-1111" and card["status"] == "pending"
                assert (await c.post(cards_path, json=dict(proof, image="Zm9v"))).status_code == 409
                assert (await c.post(cards_path, json=dict(proof, intent_key=uuid4().hex))).status_code == 409
                assert (
                    await conn.scalar(
                        text(
                            "select count(*) from jobs where shop_id=2 and kind='card_verify' and payload->>'card_id'=:id"
                        ),
                        {"id": str(card["id"])},
                    )
                    == 1
                )
                await conn.execute(
                    m.VerifiedCard.__table__.insert(),
                    [
                        {
                            "shop_id": 2,
                            "customer_id": merchant_id,
                            "last4": "4321",
                            "masked": "****4321",
                            "digest": "hidden",
                            "photo_file_id": "private",
                            "status": state,
                        }
                        for state in ["approved"] + ["rejected"] * 20
                    ],
                )
                await conn.commit()
                view = (await c.get(cards_path)).json()
                assert view["approved"] and not view["can_submit"] and view["min_amount"] == 123
                assert len(view["items"]) == 20 and all(
                    set(i) == {"id", "masked", "status"} and i["status"] == "rejected" for i in view["items"]
                )
                c.headers["x-telegram-init-data"] = child_data(user + 3)
                assert (await c.get(cards_path)).json()["items"] == []
                c.headers["x-telegram-init-data"] = child_data(user + 2)
                logo = "brand/logo"
                assert (await c.get(logo)).status_code == 404
                await conn.execute(
                    m.ShopSetting.__table__.insert(), {"shop_id": 2, "key": "miniapp_logo", "value": True}
                )
                await conn.commit()
                async with Redis.from_url(os.environ["REDIS_URL"]) as kv:
                    key = "brand-logo:2"
                    assert await kv.set(key, "-", nx=True, ex=120)
                    try:
                        assert (await c.get(logo)).status_code == 404
                        await kv.set(key, "/9j/2Q==", ex=120)
                        photo = await c.get(logo)
                        assert (
                            photo.content == bytes.fromhex("ffd8ffd9")
                            and photo.headers["content-type"] == "image/jpeg"
                        )
                        assert photo.headers["cache-control"] == "private, max-age=3600"
                    finally:
                        await kv.delete(key)
                assert (await c.get("discounts?order_id=1")).status_code == 404
                await conn.execute(
                    m.Order.__table__.update()
                    .where(m.Order.id == oid)
                    .values(amount=9000, code_discount=1000, status="pending", params={"wholesale": 7000})
                )
                for key, val in [
                    ("loyalty_enabled", True),
                    ("club_tiers", True),
                    (
                        "loyalty_tiers",
                        [
                            {"title": "B", "percent": 7, "min_spent": 10},
                            {"title": "A", "percent": 2, "min_spent": 0},
                        ],
                    ),
                ]:
                    await conn.execute(
                        m.ShopSetting.__table__.insert(), {"shop_id": 2, "key": key, "value": val}
                    )
                for name, args in [
                    ("FIX", {"kind": "fixed", "value": 4500}),
                    ("SMALL", {"value": 10, "max_discount": 500}),
                    ("WRONG", {"plan_ids": [85]}),
                    ("MIN", {"min_amount": 11000}),
                    ("STICKY", {"customer_id": None, "value": 15}),
                ]:
                    codeid = (
                        await conn.execute(
                            m.DiscountCode.__table__.insert().returning(m.DiscountCode.id),
                            {"shop_id": 2, "customer_id": merchant_id, "code": name, **args},
                        )
                    ).scalar_one()
                await conn.execute(
                    m.StickyDiscount.__table__.insert(),
                    {"shop_id": 2, "customer_id": merchant_id, "code_id": codeid},
                )
                await conn.commit()
                discounts = await c.get("discounts")
                assert discounts.is_success, discounts.text
                summary = discounts.json()
                assert summary["tier"]["title"] == "A" and summary["next_tier"]["remaining"] == 10
                assert summary["codes"][0]["sticky"] and all(
                    item["fits"] is None for item in summary["codes"]
                )
                offers = (await c.get(f"discounts?order_id={oid}")).json()["codes"]
                assert [(v["code"], v["saving"]) for v in offers[:3]] == [
                    ("FIX", 3000),
                    ("STICKY", 1500),
                    ("SMALL", 500),
                ], offers
                from types import SimpleNamespace

                from paurubot.api.routes.webapp_discounts import discounts as reference_discounts

                async with AsyncSession(conn) as session:
                    ctx = SimpleNamespace(
                        session=session,
                        shop=await session.get(m.Shop, 2),
                        customer=await session.get(m.Customer, merchant_id),
                        cfg=dict(
                            (
                                await session.execute(
                                    select(m.ShopSetting.key, m.ShopSetting.value).where(
                                        m.ShopSetting.shop_id == 2
                                    )
                                )
                            ).all()
                        ),
                    )
                    assert summary == await reference_discounts(ctx, None)
                    assert offers == (await reference_discounts(ctx, oid))["codes"]
                assert [v["reason"] for v in offers[3:]] == ["discount_min_amount", "discount_wrong_plan"]
                c.headers["x-telegram-init-data"] = child_data(user + 3)
                assert (await c.get("discounts")).json()["codes"] == []
                c.headers["x-telegram-init-data"] = child_data(user + 2)
                gift_path = "wallet/gift"
                await conn.execute(
                    m.GiftCode.__table__.insert(),
                    {"shop_id": 2, "code": "Sample", "amount": 4500, "max_uses": 2},
                )
                await conn.commit()
                assert (await c.post(gift_path, json={"code": "Missing"})).json()["detail"] == "gift_invalid"
                tries = await asyncio.gather(
                    *(c.post(gift_path, json={"code": " sample "}) for _ in range(2))
                )
                assert sorted(r.status_code for r in tries) == [200, 400], [r.text for r in tries]
                assert next(r.json() for r in tries if r.is_success) == {"amount": 4500, "balance": 4500}
                assert next(r.json() for r in tries if not r.is_success)["detail"] == "gift_already_used"
                assert (
                    await conn.execute(text("SELECT used_count FROM gift_codes WHERE shop_id=2"))
                ).scalar_one() == 1
                assert (
                    await conn.execute(text("SELECT count(*) FROM gift_redemptions WHERE shop_id=2"))
                ).scalar_one() == 1
                ledger = (
                    await conn.execute(
                        text(
                            "SELECT count(*),sum(e.amount),max(e.amount) FROM ledger_entries e JOIN ledger_journals j ON e.journal_id=j.id WHERE j.shop_id=2 AND j.kind='reward'"
                        )
                    )
                ).one()
                assert tuple(ledger) == (2, 0, 4500), ledger
                await conn.commit()
                c.headers["x-telegram-init-data"] = child_data(user + 3)
                assert (await c.post(gift_path, json={"code": "Sample"})).json()["balance"] == 4500
                c.headers["x-telegram-init-data"] = child_data(user + 2)
                assert (await c.post(gift_path, json={"code": "Sample"})).json()["detail"] == "gift_used_up"
                quote_url = "wallet/transfers/quote"
                confirm_url = "wallet/transfers/confirm"
                request = {"amount": 1000, "recipient": str(user + 3)}
                assert (await c.post(quote_url, json=request)).json()["detail"] == "transfer_off"
                await conn.execute(
                    m.ShopSetting.__table__.update()
                    .where(m.ShopSetting.shop_id == 2, m.ShopSetting.key == "child_bot_features")
                    .values(value={"forced_join": True, "wallet_transfer": True})
                )
                for key, val in [
                    ("wallet_transfer_enabled", True),
                    ("wallet_transfer_min", 500),
                    ("wallet_transfer_daily_max", 1500),
                ]:
                    await conn.execute(
                        m.ShopSetting.__table__.insert(), {"shop_id": 2, "key": key, "value": val}
                    )
                await conn.commit()
                assert (await c.post(quote_url, json=dict(request, recipient=str(user + 2)))).json()[
                    "detail"
                ] == "transfer_self"
                assert (await c.post(quote_url, json=dict(request, amount=499))).json()[
                    "detail"
                ] == "transfer_min"
                first = await c.post(quote_url, json=request)
                assert first.is_success, first.text
                offer = first.json()
                assert offer["recipient"]["telegram_id"] == user + 3
                from unittest.mock import patch

                from paurubot.core import transfer_quotes

                with patch.object(transfer_quotes, "get_settings") as config:
                    config.return_value.master_key.get_secret_value.return_value = env["MASTER_KEY"]
                    consent = transfer_quotes.decode(offer["token"], 2, merchant_id, offer["currency"])
                    expired = transfer_quotes.encode(consent.model_copy(update={"expires": 1}))
                    second = transfer_quotes.encode(
                        consent.model_copy(update={"nonce": uuid4().hex, "amount": 500})
                    )
                    expected_key = "transfer:" + transfer_quotes.journal_key(consent)
                assert (await c.post(confirm_url, json={"token": expired})).json()[
                    "detail"
                ] == "transfer_quote_expired"
                payload = {"token": offer["token"]}
                c.headers["x-telegram-init-data"] = child_data(user + 3)
                assert (await c.post(confirm_url, json=payload)).json()["detail"] == "transfer_quote_invalid"
                c.headers["x-telegram-init-data"] = child_data(user + 2)
                receipts = await asyncio.gather(*(c.post(confirm_url, json=payload) for _ in range(2)))
                assert all(r.is_success for r in receipts), [r.text for r in receipts]
                assert sorted(r.json()["replayed"] for r in receipts) == [False, True]
                assert len({r.json()["journal_id"] for r in receipts}) == 1
                assert all(r.json()["balance"] == 3500 for r in receipts)
                assert (
                    await conn.execute(
                        text(
                            "SELECT idempotency_key FROM ledger_journals WHERE shop_id=2 AND kind='transfer'"
                        )
                    )
                ).scalar_one() == expected_key
                assert (await c.post(quote_url, json=request)).json()["detail"] == "transfer_daily_max"
                assert (await c.post(confirm_url, json={"token": second})).json()["balance"] == 3000
                assert (await c.post(confirm_url, json=payload)).json()["replayed"]
                assert (
                    await conn.execute(
                        text(
                            "SELECT balance FROM ledger_accounts WHERE shop_id=2 AND customer_id=:id AND kind='wallet'"
                        ),
                        {"id": consent.recipient},
                    )
                ).scalar_one() == 6000
                await conn.commit()
                review_url = "staff/reviews"
                c.headers["x-telegram-init-data"] = child_data(user + 1)
                assert (await c.get(review_url)).status_code == 403
                assert (await c.get(review_url + "/1/receipt")).status_code == 403
                c.headers["x-telegram-init-data"] = child_data(user + 2)
                assert (await c.get(review_url + "/1/receipt")).status_code == 404
                assert (await c.get(review_url)).json() == {"items": []}
                review_ids = []
                for provider, state, meta, reason in [
                    ("card", "verifying", {}, None),
                    ("crypto", "verifying", {"late_tx": "private"}, None),
                    ("crypto", "verifying", {"late_tx": False}, None),
                    ("gateway", "disputed", {"disputed_tx": "private", "disputed_amount": "123"}, None),
                    ("gateway", "disputed", {"disputed_tx": "private", "disputed_amount": 0}, None),
                    ("gateway", "disputed", {}, "rial_order_mismatch"),
                    ("gateway", "paid", {}, None),
                ]:
                    review_ids.append(
                        (
                            await conn.execute(
                                m.Payment.__table__.insert().returning(m.Payment.id),
                                {
                                    "shop_id": 2,
                                    "customer_id": merchant_id,
                                    "purpose": "topup",
                                    "provider": provider,
                                    "amount": 250,
                                    "status": state,
                                    "idempotency_key": uuid4().hex,
                                    "meta": meta,
                                    "failure_reason": reason,
                                    "receipt_file_id": "hidden-file" if provider == "card" else None,
                                },
                            )
                        ).scalar_one()
                    )
                await conn.commit()
                reviews = await c.get(review_url)
                assert reviews.is_success, reviews.text
                queue = reviews.json()["items"]
                assert [v["id"] for v in queue] == [review_ids[i] for i in [0, 1, 3, 5]], queue
                assert queue[0]["has_receipt"] and queue[2]["review_amount"] == 123
                assert "hidden-file" not in reviews.text and "private" not in reviews.text
                assert (await c.get(f"{review_url}/{review_ids[1]}/receipt")).json()["detail"] == "no_receipt"
                from paurubot.api.routes.webapp_staff import _review_item
                from paurubot.payments.engine import awaiting_review

                async with AsyncSession(conn) as session:
                    samples = (
                        await session.scalars(
                            select(m.Payment).where(m.Payment.shop_id == 2).order_by(m.Payment.id)
                        )
                    ).all()
                    for sample in samples:
                        await session.refresh(sample, ["customer"])
                    assert queue == [_review_item(v) for v in samples if awaiting_review(v)]
                dashboard_url = "staff/dashboard"
                dashboard = await c.get(dashboard_url)
                assert dashboard.is_success, dashboard.text
                full = dashboard.json()
                assert "host" in full and "series" not in full and full["pending_receipts"] == 3, full.keys()
                c.headers["x-telegram-init-data"] = child_data(user + 3)
                assert (await c.get("reseller/desk")).status_code == 403
                reseller_id = (
                    await conn.execute(
                        m.ResellerProfile.__table__.insert().returning(m.ResellerProfile.id),
                        {"shop_id": 2, "customer_id": consent.recipient, "permissions": []},
                    )
                ).scalar_one()
                await conn.execute(
                    m.Staff.__table__.update()
                    .where(m.Staff.shop_id == 2, m.Staff.telegram_id == user + 3)
                    .values(role="reseller", reseller_profile_id=reseller_id)
                )
                await conn.commit()
                from paurubot.api.routes.webapp import reseller_desk_view

                async with AsyncSession(conn) as session:
                    ctx = SimpleNamespace(
                        session=session,
                        shop=await session.get(m.Shop, 2),
                        customer=await session.get(m.Customer, consent.recipient),
                    )
                    expected_desk = await reseller_desk_view(ctx, 3)
                actual_desk = await c.get("reseller/desk")
                assert actual_desk.json() == expected_desk, (actual_desk.text, expected_desk)
                assert (await c.get("reseller/desk?days=0")).status_code == 422
                assert (await c.get(dashboard_url)).status_code == 403
                await conn.execute(
                    m.ResellerProfile.__table__.update()
                    .where(m.ResellerProfile.id == reseller_id)
                    .values(permissions=["dashboard.view", "payments.review"])
                )
                await conn.commit()
                assert (await c.get(review_url)).status_code == 403
                approve_url = f"{review_url}/{review_ids[3]}/approve"
                assert (await c.post(approve_url)).status_code == 403
                reject_url = f"{review_url}/{review_ids[0]}/reject"
                assert (await c.post(reject_url, json={})).status_code == 403
                c.headers["x-telegram-init-data"] = child_data(user + 2)
                assert (await c.post(reject_url, json={"reason": "a" * 201})).status_code == 422
                assert (await c.post(f"{review_url}/{review_ids[5]}/approve")).status_code == 400
                wallet = text(
                    "SELECT coalesce(sum(balance),0) FROM ledger_accounts WHERE shop_id=2 AND customer_id=:id AND kind='wallet'"
                )
                before = (await conn.execute(wallet, {"id": merchant_id})).scalar_one()
                await conn.commit()
                approved = await c.post(approve_url)
                assert approved.json() == {"status": "paid", "order_settled": False}, approved.text
                assert (await c.post(approve_url)).status_code == 400
                assert (await c.post(f"{review_url}/{review_ids[3]}/reject", json={})).status_code == 409
                assert (await conn.execute(wallet, {"id": merchant_id})).scalar_one() == before + 123
                assert (
                    await conn.execute(
                        text(
                            "SELECT amount,provider_tx_id,fulfilled_at IS NOT NULL FROM payments WHERE id=:id"
                        ),
                        {"id": review_ids[3]},
                    )
                ).one() == (123, "private", True)
                assert (
                    await conn.execute(
                        text(
                            "SELECT count(*) FROM audit_log WHERE shop_id=2 AND action='payment.approved' AND entity_id=:id"
                        ),
                        {"id": review_ids[3]},
                    )
                ).scalar_one() == 1
                await conn.commit()
                assert (await c.post(f"{review_url}/{review_ids[-1]}/reject", json={})).status_code == 409
                assert (await c.post(f"{review_url}/9999999/reject", json={})).status_code == 404
                card_id = (
                    await conn.execute(
                        m.Payment.__table__.insert().returning(m.Payment.id),
                        {
                            "shop_id": 2,
                            "customer_id": merchant_id,
                            "purpose": "topup",
                            "provider": "card",
                            "amount": 70,
                            "status": "verifying",
                            "idempotency_key": uuid4().hex,
                        },
                    )
                ).scalar_one()
                await conn.commit()
                card_url = f"{review_url}/{card_id}/approve"
                decisions = await asyncio.gather(c.post(card_url), c.post(card_url))
                assert sorted(r.status_code for r in decisions) == [200, 409], [r.text for r in decisions]
                assert (await conn.execute(wallet, {"id": merchant_id})).scalar_one() == before + 193
                await conn.commit()

                async def insert_fixture(model, **fields):
                    return (
                        await conn.execute(
                            model.__table__.insert().returning(model.id), {"shop_id": 2, **fields}
                        )
                    ).scalar_one()

                plan_id = await insert_fixture(m.Plan, title="Reviewed order", delivery="stock")
                code_id = await insert_fixture(m.DiscountCode, code="review-test", value=10, max_uses=1)
                expected_wallet = before + 193
                for failure in (
                    "out_of_stock",
                    None,
                    "discount_already_used",
                    "order_expired",
                    "insufficient_balance",
                ):
                    if failure is None:
                        await insert_fixture(
                            m.StockItem, plan_id=plan_id, payload_enc="synthetic", digest=uuid4().hex
                        )
                    oid = await insert_fixture(
                        m.Order,
                        customer_id=merchant_id,
                        kind="purchase",
                        status="canceled" if failure == "order_expired" else "pending",
                        params={"stock_plan_id": plan_id},
                        plan_id=plan_id,
                        discount_code_id=code_id,
                        code_discount=10,
                        amount=10**10 if failure == "insufficient_balance" else 90,
                    )
                    pid = await insert_fixture(
                        m.Payment,
                        customer_id=merchant_id,
                        order_id=oid,
                        purpose="order",
                        provider="card",
                        amount=90,
                        status="verifying",
                        idempotency_key=uuid4().hex,
                    )
                    await conn.commit()
                    link = f"{review_url}/{pid}/approve"
                    decision = await c.post(link)
                    assert decision.json() == {"status": "paid", "order_settled": failure is None}, (
                        failure,
                        decision.text,
                    )
                    assert (await c.post(link)).status_code == 409
                    if failure:
                        expected_wallet += 90
                    assert (await conn.execute(wallet, {"id": merchant_id})).scalar_one() == expected_wallet
                    assert (
                        await conn.execute(
                            text("SELECT count(*) FROM jobs WHERE dedupe_key=:key"),
                            {"key": f"order:{oid}:provision"},
                        )
                    ).scalar_one() == int(failure is None)
                    assert (
                        await conn.execute(
                            text("SELECT payload->>'order_error' FROM jobs WHERE dedupe_key=:key"),
                            {"key": f"payment:{pid}:notify"},
                        )
                    ).scalar_one() == failure
                    assert (
                        await conn.execute(
                            text("SELECT count(*) FROM discount_redemptions WHERE order_id=:oid"),
                            {"oid": oid},
                        )
                    ).scalar_one() == int(failure is None)
                    assert (
                        await conn.execute(
                            text(
                                "SELECT count(*) FROM stock_items WHERE order_id=:oid AND status='reserved'"
                            ),
                            {"oid": oid},
                        )
                    ).scalar_one() == int(failure is None)
                    await conn.commit()
                renewal_panel = await insert_fixture(
                    m.Panel,
                    name="test-renew",
                    kind="guard",
                    base_url="https://example.invalid",
                    username="test",
                    password_enc="test",
                )
                expiry = datetime.now(UTC) + timedelta(days=2)
                custom = expiry + timedelta(days=1)
                service = await insert_fixture(
                    m.Service,
                    customer_id=merchant_id,
                    panel_id=renewal_panel,
                    panel_username="renew-test",
                    status="active",
                    expire_at=expiry,
                    data_limit=100,
                    used_bytes=1,
                    sub_token=uuid4().hex,
                )
                preview_plan = await insert_fixture(
                    m.Plan,
                    title="Preview",
                    panel_id=renewal_panel,
                    data_gb=2,
                    days=10,
                    renew_mode="extend_carry",
                )
                preview_order = await insert_fixture(
                    m.Order,
                    customer_id=merchant_id,
                    kind="renew",
                    status="pending",
                    amount=57,
                    service_id=service,
                    plan_id=preview_plan,
                )
                await conn.commit()
                preview_url = f"orders/{preview_order}/renewal-preview"
                c.headers["x-telegram-init-data"] = child_data(user + 1)
                assert (await c.get(preview_url)).status_code == 404
                c.headers["x-telegram-init-data"] = child_data(user + 2)
                from paurubot.core import renewal_preview
                from paurubot.core import settings as preview_settings

                async def compare_preview():
                    result = await c.get(preview_url)
                    assert result.is_success, result.text
                    data = result.json()
                    async with AsyncSession(conn) as session:
                        reference = await renewal_preview.for_order(
                            session,
                            await session.get(m.Customer, merchant_id),
                            await session.get(m.Order, preview_order),
                        )
                    for key in ["computed_at", "valid_until"]:
                        assert (
                            abs(
                                (
                                    datetime.fromisoformat(data.pop(key))
                                    - datetime.fromisoformat(reference.pop(key))
                                ).total_seconds()
                            )
                            < 10
                        )
                    assert data == reference, (data, reference)
                    return data

                assert (await compare_preview())["after"]["data_limit"] == 2 * 1024**3 + 100
                await conn.execute(
                    m.ShopSetting.__table__.insert(),
                    {"shop_id": 2, "key": "renew_queue_when_active", "value": True},
                )
                await conn.commit()
                preview_settings.invalidate(2)
                assert (await compare_preview())["timing"] == "queued"
                await conn.execute(
                    m.Order.__table__.update()
                    .where(m.Order.id == preview_order)
                    .values(params={"volume_only": True})
                )
                await conn.commit()
                assert (await compare_preview())["timing"] == "volume"
                for options, wanted in [
                    ({}, expiry),
                    ({"volume_only": True}, None),
                    ({"fixed_start": True, "queued_start_at": custom.isoformat()}, custom),
                    ({"combined_start": True, "queued_start_at": custom.isoformat()}, expiry),
                    ({"metered": True, "follow_expiry": True}, expiry),
                ]:
                    oid = await insert_fixture(
                        m.Order,
                        customer_id=merchant_id,
                        kind="renew",
                        status="pending",
                        params=options,
                        service_id=service,
                        amount=50,
                    )
                    pid = await insert_fixture(
                        m.Payment,
                        customer_id=merchant_id,
                        order_id=oid,
                        purpose="order",
                        provider="card",
                        amount=50,
                        status="verifying",
                        idempotency_key=uuid4().hex,
                    )
                    await conn.commit()
                    decision = await c.post(f"{review_url}/{pid}/approve")
                    assert decision.json() == {"status": "paid", "order_settled": True}, (
                        options,
                        decision.text,
                    )
                    status, run_at, params = (
                        await conn.execute(
                            text(
                                "SELECT j.status,j.run_at,o.params FROM jobs j JOIN orders o ON o.id=:oid WHERE j.dedupe_key=:key"
                            ),
                            {"oid": oid, "key": f"order:{oid}:provision"},
                        )
                    ).one()
                    assert params["queued"] is True
                    if wanted:
                        assert (
                            status == "queued"
                            and run_at == wanted
                            and datetime.fromisoformat(params["queued_until"]) == wanted
                        )
                    else:
                        assert status == "paused" and "queued_until" not in params
                    await conn.commit()
                assert (await c.get(preview_url)).json()["detail"] == "renewal_preview_busy"
                direct_id = await insert_fixture(
                    m.Order, customer_id=merchant_id, kind="purchase", status="pending", amount=75
                )
                expensive_id = await insert_fixture(
                    m.Order, customer_id=merchant_id, kind="purchase", status="pending", amount=10**10
                )
                empty_id = await insert_fixture(
                    m.Order,
                    customer_id=merchant_id,
                    kind="purchase",
                    status="pending",
                    amount=25,
                    plan_id=plan_id,
                    params={"stock_plan_id": plan_id},
                )
                await conn.commit()
                endpoint = f"orders/{direct_id}/pay"
                wallet_method = {"method": "wallet"}
                c.headers["x-telegram-init-data"] = child_data(user + 1)
                assert (await c.post(endpoint, json=wallet_method)).status_code == 404
                c.headers["x-telegram-init-data"] = child_data(user + 2)
                assert (await c.post(endpoint, json={"method": "BAD!"})).status_code == 422
                for target, detail in [(expensive_id, "insufficient_balance"), (empty_id, "out_of_stock")]:
                    failure = await c.post(f"orders/{target}/pay", json=wallet_method)
                    assert failure.status_code == 400 and failure.json()["detail"] == detail, failure.text
                assert (await conn.execute(wallet, {"id": merchant_id})).scalar_one() == expected_wallet
                await conn.commit()
                purchases = await asyncio.gather(
                    c.post(endpoint, json=wallet_method), c.post(endpoint, json=wallet_method)
                )
                assert sorted(r.status_code for r in purchases) == [200, 409], [r.text for r in purchases]
                assert (
                    next(r.json() for r in purchases if r.is_success)
                    == (await c.get(f"orders/{direct_id}")).json()
                )
                assert (await conn.execute(wallet, {"id": merchant_id})).scalar_one() == expected_wallet - 75
                assert (
                    await conn.execute(
                        text("SELECT count(*) FROM jobs WHERE dedupe_key=:key"),
                        {"key": f"order:{direct_id}:provision"},
                    )
                ).scalar_one() == 1
                await conn.commit()
                reason = "رسید ناخوانا"
                rejected = await c.post(reject_url, json={"reason": reason})
                assert rejected.json() == {"status": "failed"}, rejected.text
                assert (await c.post(reject_url, json={})).status_code == 409
                assert review_ids[0] not in [v["id"] for v in (await c.get(review_url)).json()["items"]]
                assert (
                    await conn.execute(
                        text("SELECT review_note FROM payments WHERE id=:id AND shop_id=2"),
                        {"id": review_ids[0]},
                    )
                ).scalar_one() == reason
                assert (
                    await conn.execute(
                        text(
                            "SELECT count(*) FROM jobs WHERE shop_id=2 AND kind IN ('payment_rejected','review_decided') AND payload->>'payment_id'=:id"
                        ),
                        {"id": str(review_ids[0])},
                    )
                ).scalar_one() == 2
                await conn.commit()
                c.headers["x-telegram-init-data"] = child_data(user + 3)
                scoped = (await c.get(dashboard_url)).json()
                assert set(scoped) == {"reseller", "active_services", "orders_month", "spent_month"}, scoped
                assert scoped["reseller"]["balance"] == 6000
                await conn.execute(
                    m.ResellerProfile.__table__.update()
                    .where(m.ResellerProfile.id == reseller_id)
                    .values(is_active=False)
                )
                await conn.commit()
                assert (await c.get(dashboard_url)).status_code == 403
                c.headers["x-telegram-init-data"] = child_data(user + 2)
                thread_path = "own/partner-tickets"
                opened = await c.post(thread_path, json={"subject": "نمونه", "body": "سوال"})
                assert opened.status_code == 201, opened.text
                assert (await c.get(thread_path)).json()["items"][0]["id"] == 1
                assert (await c.post(thread_path + "/1/reply", json={"body": "next"})).json()[
                    "status"
                ] == "open"
                thread = (await c.get(thread_path + "/1")).json()
                assert [v["body"] for v in thread["messages"]] == ["سوال", "next"]
                assert (await c.get(thread_path + "/99")).status_code == 404
                await conn.execute(text("UPDATE partner_tickets SET status='closed'"))
                await conn.commit()
                assert (await c.post(thread_path + "/1/reply", json={"body": "blocked"})).status_code == 422
                c.headers["x-telegram-init-data"] = child_data(user + 1)
                assert (await c.get(thread_path + "/1")).status_code == 403
                assert (await c.get("own/admins")).status_code == 403
                c.headers["x-telegram-init-data"] = other
                claim = {"spin_id": 1, "service_id": 1}
                assert (await c.post("wheel/claim", json=claim)).status_code == 409
                c.headers["x-telegram-init-data"] = raw
                assert (await c.post("wheel/claim", json=dict(claim, spin_id=0))).status_code == 422
                assert (await c.post("wheel/claim", json=dict(claim, service_id=99999))).status_code == 409
                await conn.execute(
                    text(
                        "UPDATE services SET status='active',data_limit=1024,expire_at=now()+interval '1 day' WHERE id=1"
                    )
                )
                await conn.execute(
                    text("UPDATE wheel_spins SET delivery=json_build_object('deadline',1) WHERE id=1")
                )
                await conn.commit()
                assert (await c.post("wheel/claim", json=claim)).status_code == 409
                await conn.execute(text("UPDATE wheel_spins SET delivery=NULL WHERE id=1"))
                await conn.commit()
                claims = await asyncio.gather(
                    c.post("wheel/claim", json=claim), c.post("wheel/claim", json=claim)
                )
                assert sorted(r.status_code for r in claims) == [200, 409], [r.text for r in claims]
                claimed = next(r.json()["order_id"] for r in claims if r.is_success)
                assert (await c.get(targets)).json()["ids"] == []
                assert (
                    await conn.execute(
                        text("SELECT amount,status,params FROM orders WHERE id=:oid AND source='wheel'"),
                        {"oid": claimed},
                    )
                ).one() == (0, "paid", {"wheel_spin": 1, "extra_gb": 1})
                assert (
                    await conn.execute(
                        text("SELECT count(*) FROM jobs WHERE dedupe_key=:key"),
                        {"key": f"order:{claimed}:provision"},
                    )
                ).scalar_one() == 1
                info = (await c.get("wheel")).json()
                assert not info["enabled"] and info["last_spin"]["kind"] == "volume", info
                assert (await c.post("wheel/spin")).status_code == 409

                async def configure_shop(**cfg):
                    for key, val in cfg.items():
                        await conn.execute(
                            text(
                                "INSERT INTO shop_settings(shop_id,key,value) VALUES(1,:key,cast(:v as json)) ON CONFLICT(shop_id,key) DO UPDATE SET value=excluded.value"
                            ),
                            {"key": key, "v": json.dumps(val)},
                        )
                    await conn.commit()

                await configure_shop(
                    wheel_enabled=True,
                    wheel_buyers_only=False,
                    wheel_resellers_enabled=True,
                    wheel_claim_hours=2,
                    wheel_service_panel=1,
                )
                assert (await c.get("wheel")).json()["reason"] == "wheel_wait"
                for kind in ["points", "discount", "days", "volume", "service", "wallet"]:
                    await conn.execute(text("UPDATE customers SET bonus_spins=1 WHERE id=:id"), {"id": cid})
                    await configure_shop(
                        wheel_prizes=[
                            {"kind": kind, "label": "win", "value": 5, "weight": 1},
                            {"kind": "nothing", "label": "unused", "value": 0, "weight": 0},
                        ]
                    )
                    spins = await asyncio.gather(c.post("wheel/spin"), c.post("wheel/spin"))
                    assert sorted(r.status_code for r in spins) == [200, 409], (kind, [r.text for r in spins])
                    won = next(r.json() for r in spins if r.is_success)
                    assert won["prize"]["kind"] == kind and won["bonus_spins"] == 0 and won["won"]
                    if kind == "discount":
                        assert won["code"].startswith("W")
                    if kind == "service":
                        assert (
                            await conn.execute(
                                text(
                                    "SELECT count(*) FROM orders WHERE source='wheel' AND params->>'wheel_spin'=:id"
                                ),
                                {"id": str(won["spin_id"])},
                            )
                        ).scalar_one() == 1
                    if kind == "points":
                        assert (
                            await conn.execute(
                                text("SELECT delta FROM club_entries WHERE event=:key"),
                                {"key": f"wheel:{won['spin_id']}"},
                            )
                        ).scalar_one() == 5
                for style, maximum in [("dice", 6), ("slot", 64)]:
                    await conn.execute(
                        text(
                            "UPDATE wheel_spins SET created_at=now()-interval '2 days' WHERE customer_id=:id"
                        ),
                        {"id": cid},
                    )
                    await configure_shop(wheel_style=style)
                    rolled = (await c.post("wheel/spin")).json()
                    assert 1 <= rolled["rolled"] <= maximum and rolled["spin_id"] == 0, rolled
                claim_path = "referral/claim"
                assert (await c.post(claim_path)).json()["detail"] == "referral_config_off"
                await configure_shop(
                    referral_enabled=True,
                    referral_reward_mode="both",
                    referral_config_every=2,
                    referral_config_counts="purchase",
                    referral_config_source="custom",
                    referral_config_panel_id=1,
                )
                await conn.execute(
                    m.Customer.__table__.insert(),
                    [
                        {"shop_id": 1, "telegram_id": 90000000 + i, "referrer_id": cid, "is_banned": i == 4}
                        for i in range(5)
                    ],
                )
                await conn.commit()
                assert (await c.post(claim_path)).json()["detail"] == "referral_config_not_enough"
                await configure_shop(referral_config_counts="join")
                rewards = await asyncio.gather(c.post(claim_path), c.post(claim_path))
                assert sorted(r.status_code for r in rewards) == [200, 409], [r.text for r in rewards]
                reward = next(r.json() for r in rewards if r.is_success)
                assert (
                    reward["cash"] and reward["config"]["available"] == 1 and reward["config"]["counted"] == 4
                ), reward
                assert next(r.json()["detail"] for r in rewards if not r.is_success) == "referral_config_wait"
                await conn.execute(
                    text("UPDATE orders SET status='failed' WHERE id=:oid"), {"oid": reward["order_id"]}
                )
                await conn.execute(
                    text(
                        "UPDATE referral_claims SET created_at=now()-interval '10 seconds' WHERE customer_id=:id"
                    ),
                    {"id": cid},
                )
                await configure_shop(
                    referral_reward_mode="config", referral_config_source="plan", referral_config_plan_id=1
                )
                plan_reward = (await c.post(claim_path)).json()
                assert not plan_reward["cash"] and plan_reward["config"]["available"] == 1, plan_reward
                assert plan_reward["config"]["reward"]["plan_title"] == "Test"
                from rust_panel_fixture import local_panel

                with local_panel() as endpoint:
                    password_enc = panel_key.encrypt(b"local-only").decode()
                    await conn.execute(
                        m.Panel.__table__.update()
                        .where(m.Panel.id == 1)
                        .values(**endpoint, password_enc=password_enc, is_active=True)
                    )
                    await conn.commit()
                    assert (await c.get("services/1?refresh=bad")).status_code == 422
                    assert (await c.get("services/1")).json()["service"]["data_limit"] == 1024
                    for _ in range(2):
                        refreshed = await c.get("services/1?refresh=true")
                        assert refreshed.is_success, refreshed.text
                        service_view = refreshed.json()["service"]
                        assert service_view["used_bytes"] == 187 and service_view["data_limit"] == 2048, (
                            service_view
                        )
                    from paurubot.core.usage_history import period_key

                    async with AsyncSession(conn) as session:
                        expected_key = period_key(await session.get(m.Service, 1))
                    observed = (
                        await conn.execute(
                            text(
                                "select period_key,used_bytes,break_before from service_usage where service_id=1 and source='poll' order by observed_at desc"
                            )
                        )
                    ).first()
                    assert observed == (expected_key, 187, True), observed
                    old = await conn.scalar(text("select sub_token from services where id=1"))
                    rotated = await c.post("services/1/revoke")
                    assert rotated.is_success, rotated.text
                    token_after, subscription = (
                        await conn.execute(text("select sub_token,subscription_url from services where id=1"))
                    ).one()
                    assert (
                        token_after != old
                        and len(token_after) == 32
                        and subscription.endswith("/sub/rotated")
                    )
                    async with Redis.from_url(os.environ["REDIS_URL"]) as kv:
                        assert not await kv.exists("lock:service:modify:1")
                    assert (await c.get("services/1/devices")).status_code == 409
                    for kind in ("xui", "rebecca"):
                        await conn.execute(
                            m.Panel.__table__.update().where(m.Panel.id == 1).values(kind=kind)
                        )
                        await conn.commit()
                        devices = await c.get("services/1/devices")
                        assert devices.json() == {
                            "count": 2,
                            "limit": 0,
                            "addresses": ["192.0.2.x", "2001:0db8:0000:…"],
                        }, devices.text
                    await conn.execute(
                        m.Panel.__table__.update().where(m.Panel.id == 1).values(kind="pasarguard")
                    )
                    await conn.commit()
                    links = await c.get("services/1/links")
                    assert links.json() == {
                        "links": [
                            "vless://test@example.invalid:443",
                            "tg://socks?server=example.invalid&port=1080",
                        ],
                        "telegram_proxies": {"1": "https://t.me/socks?server=example.invalid&port=1080"},
                    }, links.text
                    lookup = "foxima/external-renewal/lookup"
                    payload = {"panel_id": 1, "username": " alice "}
                    found = await c.post(lookup, json=payload)
                    assert found.json() == {
                        "panel_id": 1,
                        "username": "alice",
                        "status": "active",
                        "data_limit": 512,
                        "used_bytes": 128,
                        "expire_at": "2023-11-14T22:13:20+00:00",
                    }, found.text
                    bob = await c.post(lookup, json=dict(payload, username="bob"))
                    assert bob.json()["expire_at"] == "2025-01-02T03:04:05+00:00", bob.text
                    assert (
                        await c.post(lookup, json=dict(payload, panel_id=created_plan["panel_id"]))
                    ).status_code == 404
                    assert (await c.post(lookup, json=dict(payload, username="../"))).status_code == 404
                atlas_path = "foxima/atlaspay-custom/"
                pid = await insert_fixture(
                    m.Payment,
                    shop_id=1,
                    customer_id=cid,
                    provider="atlaspay",
                    status="pending",
                    purpose="topup",
                    amount=5342,
                    idempotency_key=uuid4().hex,
                )
                await conn.commit()
                assert (await c.post(atlas_path + "init", json={"payment_id": pid})).status_code == 403
                encrypted = (
                    secretbox._fernet(env["MASTER_KEY"].encode(), "payment")
                    .encrypt(b"test-only-atlas")
                    .decode()
                )
                await configure_shop(atlaspay_payment_mode="custom", atlaspay_api_key={"enc": encrypted})
                assert (await c.post(atlas_path + "init", json={"payment_id": 999999999})).status_code == 404
                for _ in range(2):
                    order = await c.post(atlas_path + "init", json={"payment_id": pid})
                    assert order.is_success, order.text
                    assert order.json()["order"]["external_id"] == "local-501"
                assert len(events) == 1 and events[0][1]["amount"] == 53420, events
                assert (
                    await c.post(atlas_path + "receipt", json={"external_id": "other-501"})
                ).status_code == 404
                assert (
                    await c.post(atlas_path + "receipt", json={"external_id": "../path"})
                ).status_code == 422
                receipt = await c.post(
                    atlas_path + "receipt", json={"external_id": "local-501", "tracking_code": "123"}
                )
                assert receipt.is_success and receipt.json()["accepted"], receipt.text
                assert events[-1] == (
                    "/v1/custom/orders/local-501/receipt",
                    {"tracking_code": "123", "receipt_url": ""},
                ), events
                await conn.execute(
                    text(
                        "DELETE FROM shop_settings WHERE shop_id=1 AND key IN ('atlaspay_api_key','atlaspay_payment_mode')"
                    )
                )
                await conn.commit()
                claim_path = "foxima/crypto/submit-hash"
                payment_id = await conn.scalar(
                    text(
                        "update payments set provider_amount=531 where shop_id=1 and customer_id=:id and provider='crypto' returning id"
                    ),
                    {"id": cid},
                )
                assert payment_id
                await conn.commit()
                claim = dict(
                    network="usdt_trc20",
                    payment_id=payment_id,
                    tx_input="https://tronscan.org/#/transaction/" + "a" * 64,
                    expected_units=1,
                    received_units=999,
                )
                assert (await c.post(claim_path, json=claim)).status_code == 403
                await configure_shop(crypto_manual_hash_enabled=True)
                assert (await c.post(claim_path, json=dict(claim, tx_input="bad claim !"))).status_code == 422
                assert (await c.post(claim_path, json=dict(claim, payment_id=99999999))).status_code == 404
                results = await asyncio.gather(c.post(claim_path, json=claim), c.post(claim_path, json=claim))
                assert sorted(r.status_code for r in results) == [200, 409], [r.text for r in results]
                result = next(r.json() for r in results if r.is_success)
                assert (
                    result["chain"] == "tron"
                    and result["status"] == "pending"
                    and result["tx_hash"] == "a" * 64
                )
                assert (
                    await conn.execute(
                        text("select expected_units,received_units from crypto_hash_claims where id=:id"),
                        {"id": result["id"]},
                    )
                ).one() == (531, 0)
                assert (
                    await conn.scalar(text("select status from payments where id=:id"), {"id": payment_id})
                ) == "pending"
                await conn.commit()
                from paurubot.api.routes.webapp import catalog_view
                from paurubot.core import settings as catalog_settings

                location = await insert_fixture(m.Location, shop_id=1, title="West", flag="W")
                category = await insert_fixture(m.Category, shop_id=1, title="Family")
                sub = await insert_fixture(m.Category, shop_id=1, title="Plus", parent_id=category)
                plan = await insert_fixture(
                    m.Plan,
                    shop_id=1,
                    title="Catalog test",
                    price=64000,
                    category_id=sub,
                    location_id=location,
                    panel_id=1,
                    button_style={"emoji": "🔥", "badge": "New"},
                )
                await insert_fixture(
                    m.Plan, shop_id=1, title="Hidden", price=60000, panel_id=1, audience="resellers"
                )
                await conn.execute(text("update panels set is_active=true,national_mode=false where id=1"))
                await conn.execute(text("update customers set tier_percent=5 where id=:id"), {"id": cid})
                await configure_shop(
                    custom_buy_enabled=True,
                    custom_panel_id=1,
                    catalog_discount_percent=10,
                    catalog_discount_category_ids=[sub],
                    usdt_rate=60000,
                    panel_fx_pricing={"1": {"enabled": True, "usd_price": "1.025", "multiplier": "1.5"}},
                )
                async with AsyncSession(conn) as session:
                    ctx = SimpleNamespace(
                        session=session,
                        shop=await session.get(m.Shop, 1),
                        customer=await session.get(m.Customer, cid),
                        cfg=await catalog_settings.load(session, 1, fresh=True),
                    )
                    expected_catalog = await catalog_view(ctx)
                await conn.commit()
                response = await c.get("catalog")
                assert response.is_success, response.text
                assert response.json() == expected_catalog, (response.json(), expected_catalog)
                price = next(v for v in expected_catalog["plans"] if v["id"] == plan)
                assert price["base_price"] == 92000 and price["price"] == 78700, price
                await conn.execute(
                    text("update customers set hidden_panel_ids='[1]' where id=:id"), {"id": cid}
                )
                await conn.commit()
                assert all(v["panel_id"] != 1 for v in (await c.get("catalog")).json()["plans"])
                c.headers["x-telegram-init-data"] = other
                await conn.execute(text("UPDATE customers SET is_banned=true"))
                await conn.commit()
                assert (await c.get("gate")).status_code == 403
            print("Mini App customer, merchant, inventory, reporting, usage and isolation checks passed")
        finally:
            atlas.shutdown()
            atlas.server_close()
            if proc and proc.returncode is None:
                proc.terminate()
                await proc.wait()
            await conn.rollback()
            await conn.execute(text(f"DROP SCHEMA {schema} CASCADE"))
            await conn.commit()
    await engine.dispose()


if __name__ == "__main__":
    asyncio.run(main())
