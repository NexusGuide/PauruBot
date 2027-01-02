"""Run native admin contracts in a private schema built from the full Python ORM."""

import asyncio
import json
import os
import re
import subprocess
import sys
from datetime import UTC, datetime, timedelta
from hashlib import sha256
from pathlib import Path
from urllib.parse import urlsplit
from uuid import uuid4

import httpx
from redis import Redis
from sqlalchemy import text
from sqlalchemy.ext.asyncio import AsyncSession, create_async_engine

from paurubot.db import models as m
from paurubot.db.base import Base
from paurubot.db.models.ops import BroadcastRecipient


async def seed(db, initial):
    from paurubot.security import secretbox

    db.add_all([m.Shop(title="Test", bot_username="demo"), m.Shop(title="Foreign")])
    await db.flush()
    db.add_all(
        [
            m.Staff(shop_id=1, role="owner", telegram_id=10001, password_hash=initial),
            m.Staff(shop_id=1, role="support"),
            m.Customer(shop_id=1, telegram_id=101, username="demo"),
            m.Panel(
                shop_id=1,
                kind="marzban",
                name="A",
                stats={
                    "nodes": [
                        None,
                        {"name": "edge", "status": "Online", "ignored": "node_extra"},
                        {"id": 7, "message": "X" * 250},
                    ]
                },
                options={
                    "api_token_enc": "fixture_private",
                    "allow_trials": True,
                    "unknown": "fixture_private",
                },
                base_url="https://example.org",
                username="test",
                password_enc="test",
            ),
            m.TrustChannel(shop_id=1, chat_id=11),
            m.ForcedChannel(shop_id=1, chat_id="@test", title="demo", url=""),
            m.Category(shop_id=2, title="Foreign"),
            m.Broadcast(shop_id=1, text="example"),
            m.Broadcast(shop_id=1, status="done"),
            m.Broadcast(shop_id=2, status="done"),
            m.GiftCode(shop_id=1, code="TEST", amount=5000),
            m.DiscountCode(shop_id=1, code="SAVE", value=10),
        ]
    )
    await db.flush()
    db.add_all(
        [
            m.Order(
                shop_id=1,
                customer_id=1,
                kind="purchase",
                status="completed",
                completed_at=datetime.now(UTC),
                amount=9000,
            ),
            m.Plan(shop_id=1, panel_id=1, title="test", price=10000, days=30, data_gb=1),
            BroadcastRecipient(broadcast_id=2, customer_id=1, reason="failed"),
            BroadcastRecipient(broadcast_id=1, customer_id=1, reason="blocked"),
        ]
    )
    await db.flush()
    db.add_all(
        [
            m.DiscountRedemption(shop_id=1, customer_id=1, code_id=1, order_id=1, amount=1000),
            m.GiftRedemption(shop_id=1, customer_id=1, code_id=1, amount=5000),
        ]
    )
    db.add_all(
        [
            m.Service(
                shop_id=1,
                customer_id=1,
                panel_id=1,
                panel_username="demo",
                status="active",
                data_limit=100,
                expire_at=datetime.now(UTC) + timedelta(days=1),
            ),
            m.ShopDomain(shop_id=1, host="shop.test"),
            m.Payment(
                shop_id=1,
                customer_id=1,
                purpose="topup",
                provider="card",
                amount=130,
                status="verifying",
                idempotency_key="reject-me",
            ),
            m.Payment(
                shop_id=1,
                customer_id=1,
                purpose="topup",
                provider="card",
                amount=130,
                status="paid",
                idempotency_key="paid",
            ),
            *[
                m.Payment(
                    shop_id=1,
                    customer_id=1,
                    purpose="topup",
                    provider="card",
                    amount=130,
                    status="verifying",
                    receipt_file_id="fake",
                    idempotency_key=f"old-{idx}",
                    meta={"receipt_at": stamp},
                    claim_token="locked" if idx == 4 else None,
                )
                for idx, stamp in enumerate(
                    [
                        "2020-01-01T10:00:00+00:00",
                        "2020-02-31T10:00:00Z",
                        "2099-01-01T10:00:00Z",
                        "2020-01-01T10:00:00",
                        "2020-01-01T10:00:00Z",
                    ]
                )
            ],
            m.Ticket(shop_id=1, customer_id=1, subject="demo support", status="closed"),
            m.ServiceClaim(shop_id=1, customer_id=1, panel_id=1, panel_username="claim"),
            m.Order(shop_id=1, customer_id=1, kind="purchase", status="failed", amount=150),
        ]
    )
    await db.flush()
    db.add(m.Shop(title="Child", parent_id=1, own_mode="partner_panels", own_owner_customer_id=1))
    await db.flush()
    db.add_all(
        [
            m.ShopSetting(
                shop_id=1,
                key="cron_overrides",
                value={
                    "payments.sweep": {"enabled": False, "interval_seconds": 120},
                    "worker.heartbeat": {"enabled": False, "interval_seconds": 10},
                },
            ),
            m.TicketMessage(
                ticket_id=1,
                author_type="staff",
                attachment_mime="text/plain",
                attachment_name="attachment.txt",
                attachment_data=b"hello",
                attachment_size=5,
            ),
            m.TicketMessage(
                ticket_id=1,
                author_type="staff",
                attachment_mime="text/plain",
                attachment_name="attachment.txt",
                attachment_data=b"private",
                attachment_size=7,
                is_internal=True,
            ),
            m.TicketMessage(ticket_id=1, author_type="staff", attachment_expired=True),
            m.ShopSetting(shop_id=1, key="languages", value=["en"]),
            m.ShopSetting(shop_id=3, key="languages", value=["fa"]),
            m.ShopSetting(shop_id=3, key="trial_enabled", value=True),
            m.ShopSetting(shop_id=1, key="child_bot_default_features", value={"trials": False}),
        ]
    )
    db.add(m.CancellationRequest(shop_id=1, customer_id=1, service_id=1))
    from paurubot.db.models import foxima as fx

    db.add_all(
        [
            m.ShopSetting(
                shop_id=1, key="rialit_api_key", value={"enc": secretbox.encrypt("payment", "secret_fixture")}
            ),
            m.ShopSetting(shop_id=1, key="ticket_body_max", value=5100),
            m.ShopSetting(shop_id=1, key="account_keyboard_layout", value=[["back", "back", "invalid"]]),
            fx.CardSmsDeposit(shop_id=1, fingerprint="test"),
            fx.CardSmsDeposit(shop_id=2, fingerprint="other"),
            fx.ServiceDispute(shop_id=1, service_id=1, customer_id=1, message="help"),
            fx.ServiceDispute(shop_id=1, service_id=1, customer_id=1, message="old", status="closed"),
            fx.TronadoDisputeEvent(shop_id=1, event_id="local", dispute_id="demo"),
            fx.ClientTelemetryEvent(shop_id=1, action="hello"),
            fx.PublicTrustQueue(shop_id=1, event_kind="new_sub", text="آ" * 300),
        ]
    )

    from paurubot.db.models import partner as pm

    db.add(
        m.Panel(
            shop_id=3,
            kind="marzban",
            name="child",
            base_url="https://example.org",
            username="test",
            password_enc="test",
        )
    )
    db.add(m.Customer(shop_id=3, telegram_id=320))
    await db.flush()
    db.add_all(
        [
            m.Plan(shop_id=3, panel_id=2, title="child", price=500, days=30, data_gb=1),
            m.Plan(shop_id=3, panel_id=2, title="child2", price=2000, days=30, data_gb=1),
        ]
    )
    common = dict(parent_shop_id=1, shop_id=3)
    db.add_all(
        [
            pm.PartnerBotConfig(**common, customer_id=1),
            pm.PartnerPanelBinding(shop_id=3, parent_panel_id=1, child_panel_id=2),
            pm.PartnerTicket(**common, customer_id=1, subject="help"),
            pm.PartnerTicket(parent_shop_id=2, shop_id=3, customer_id=1, subject="foreign"),
            pm.PartnerApplication(parent_shop_id=1, customer_id=1),
            pm.PartnerApplication(parent_shop_id=2, customer_id=1),
            pm.PartnerPreset(parent_shop_id=2, name="other"),
            pm.PartnerPayoutRequest(**common, customer_id=1, amount=200, method="parent_wallet"),
            pm.PartnerPayoutRequest(**common, customer_id=1, amount=300),
            pm.PartnerPayoutRequest(**common, customer_id=1, amount=1200),
        ]
    )
    for status, amount, delay in [("earned", 1000, -1), ("reversed", 500, -1), ("earned", 750, 1)]:
        order = m.Order(shop_id=3, customer_id=2, kind="purchase", status="completed", amount=5000)
        db.add(order)
        await db.flush()
        db.add(
            pm.PartnerOrderLedger(
                **common,
                order_id=order.id,
                panel_id=2,
                sale_amount=5000,
                data_gb=1,
                partner_share=amount,
                status=status,
                matures_at=datetime.now(UTC) + timedelta(days=delay),
            )
        )

    for shop in (1, 2):
        lottery = m.Lottery(
            shop_id=shop,
            title="seed",
            prize="demo",
            starts_at=datetime(2020, 1, 1, tzinfo=UTC),
            ends_at=datetime(2099, 1, 1, tzinfo=UTC),
        )
        db.add(lottery)
        await db.flush()
        if shop == 1:
            db.add(m.LotteryEntry(lottery_id=lottery.id, customer_id=1, tickets=5))
    db.add_all(
        [
            m.Customer(shop_id=1, telegram_id=103, username="agent", marketing_opt_out=True),
            m.Customer(shop_id=1, telegram_id=104, username="child", referrer_id=3, marketing_opt_out=True),
        ]
    )
    await db.flush()
    db.add(
        m.ResellerProfile(
            shop_id=1,
            customer_id=3,
            billing_mode="usage",
            gb_price=121,
            billing_debt=75,
            credit_limit=500,
            permissions=[
                "reports.read",
                "tickets.read",
                "tickets.reply",
                "services.write",
                "services.create",
                "resellers.bot",
                "dashboard.view",
                "resellers.sub",
            ],
        )
    )
    await db.flush()
    start = datetime(2025, 1, 1, 12, 0, 0, 123000, tzinfo=UTC)
    db.add_all(
        m.ResellerBillingSnapshot(
            shop_id=1,
            profile_id=1,
            period_start=start,
            period_end=start + timedelta(hours=i),
            used_bytes=i * 10_000_000_000,
            service_hours=i,
            amount=i,
            charged=i,
            debt_after=0,
        )
        for i in range(1, 503)
    )
    db.add(m.Ticket(shop_id=1, customer_id=3, subject="reseller support", status="closed"))
    await db.flush()
    db.add_all(
        [
            m.TicketMessage(
                ticket_id=2,
                author_type="staff",
                attachment_mime="text/plain",
                attachment_data=payload,
                attachment_size=len(payload),
                is_internal=hidden,
            )
            for payload, hidden in [(b"visible", False), (b"secret", True)]
        ]
    )
    db.add(
        m.Service(
            shop_id=1,
            customer_id=3,
            panel_id=1,
            panel_username="usagefixture",
            status="expired",
            used_bytes=536870912,
            billed_bytes=900000000,
        )
    )
    db.add(m.ResellerProfile(shop_id=1, customer_id=4, parent_id=1))
    db.add(m.Staff(shop_id=1, role="reseller", reseller_profile_id=1))
    db.add(
        m.Panel(
            shop_id=1,
            kind="pasarguard",
            name="Accounts",
            base_url="https://example.org",
            username="test",
            password_enc="test",
        )
    )
    db.add(m.TrialGrant(shop_id=1, customer_id=3, panel_id=1, status="issued"))
    db.add(m.TrialGrant(shop_id=1, customer_id=1, panel_id=1, status="issued"))
    db.add(
        m.Order(
            shop_id=1,
            customer_id=4,
            kind="purchase",
            status="completed",
            amount=500,
            completed_at=datetime.now(UTC),
        )
    )
    db.add_all(
        [
            m.StockItem(
                shop_id=1,
                plan_id=1,
                digest="old",
                status="sold",
                payload_enc=secretbox.encrypt("stock", "legacy"),
            ),
            m.StockItem(
                shop_id=3, plan_id=2, digest="foreign", payload_enc=secretbox.encrypt("stock", "other")
            ),
        ]
    )
    db.add_all(
        [
            m.Order(id=999, shop_id=1, customer_id=4, kind="purchase", status="paid", amount=100),
            m.Order(
                id=998,
                shop_id=1,
                customer_id=4,
                kind="purchase",
                status="paid",
                amount=200,
                params={"queued": True, "queued_until": "2099-01-01T00:00:00+00:00"},
            ),
        ]
    )
    fixture_token = secretbox.encrypt("bot-token", "12345:fixture")
    db.add(
        m.Shop(
            title="Reseller",
            parent_id=1,
            reseller_profile_id=1,
            status="suspended",
            bot_token_enc=fixture_token,
        )
    )
    await db.flush()
    db.add(
        m.Job(
            shop_id=4,
            queue="notify",
            kind="sample",
            payload={"private": "hidden"},
            status="failed",
            last_error="timeout",
        )
    )
    db.add_all(
        [
            m.ShopSetting(shop_id=1, key="typed_confirm_enabled", value=True),
            m.ShopSetting(shop_id=1, key="typed_confirm_refund_min", value=150),
        ]
    )
    await db.execute(text("UPDATE customers SET club_points=12 WHERE id=1"))
    await db.execute(
        text(
            "INSERT INTO club_entries(shop_id,customer_id,delta,balance,event,reason,created_at) VALUES(1,1,12,12,'order:2','test',now())"
        )
    )
    candidates = [
        m.Customer(shop_id=1, telegram_id=telegram, blocked_bot_at=datetime.now(UTC))
        for telegram in (105, 106)
    ]
    db.add_all(candidates)
    await db.flush()
    db.add(
        m.PanelAccount(
            shop_id=1,
            panel_id=1,
            customer_id=candidates[1].id,
            username="offline",
            password_enc="test",
            status="expired",
        )
    )
    await db.flush()
    db.add(
        m.Shop(
            title="Owned",
            parent_id=1,
            own_account_id=1,
            own_mode="own_panel",
            status="suspended",
            bot_token_enc=fixture_token,
        )
    )
    await db.flush()
    db.add_all([m.ResellerApplication(shop_id=1, customer_id=v.id) for v in candidates])
    from paurubot.ledger import wallet

    db.add(
        m.Service(
            id=9501,
            shop_id=1,
            customer_id=6,
            panel_id=1,
            panel_username="void-fixture",
            status="expired",
            auto_renew={"mode": "renew", "plan_id": 1},
        )
    )
    await db.flush()
    db.add(
        m.Order(
            id=9501,
            shop_id=1,
            customer_id=6,
            kind="purchase",
            status="completed",
            amount=130,
            service_id=9501,
            completed_at=datetime.now(UTC),
        )
    )
    await db.flush()
    for pid in (9501, 9502):
        db.add(
            m.Payment(
                id=pid,
                shop_id=1,
                customer_id=6,
                order_id=9501 if pid == 9501 else None,
                purpose="order" if pid == 9501 else "topup",
                provider="card",
                amount=130,
                status="paid",
                fulfilled_at=datetime.now(UTC),
                idempotency_key=f"void-fixture-{pid}",
            )
        )
        await wallet.topup(db, 1, 6, 130, provider="card", payment_id=pid)
        await wallet.charge(db, 1, 6, 130, order_id=pid)
    db.add(m.ShopSetting(shop_id=1, key="card_sms_enabled", value=True))
    db.add(
        m.ShopSetting(
            shop_id=1,
            key="card_sms_secret",
            value={"enc": secretbox.encrypt("payment", "test-forwarder-123456789012345")},
        )
    )
    db.add(
        m.ShopSetting(
            shop_id=1,
            key="tronado_ipn_key",
            value={"enc": secretbox.encrypt("payment", "test-signed-dispute")},
        )
    )
    for pid, amount in enumerate([120000, 123000, 123000, 124000], 9601):
        db.add(
            m.Payment(
                id=pid,
                shop_id=1,
                customer_id=6,
                status="pending",
                provider="card",
                purpose="topup",
                amount=amount,
                idempotency_key=f"sms-test-{pid}",
            )
        )
    await db.execute(text("update orders set completed_at=now() where id=1"))
    for days, ok in [(0, True), (0, False), (3, True), (9, False)]:
        db.add(
            m.PanelCheck(
                panel_id=1,
                checked_at=datetime.now(UTC) - timedelta(days=days),
                ok=ok,
                latency_ms=71 if ok and days == 0 else 200,
            )
        )
    await db.commit()


def exercise(c, login, cache):
    # Every registered operation in this batch must have at least one successful HTTP test.
    src = Path(__file__).resolve().parents[1] / "rust/server/src"
    registry = (src / "management/mod.rs").read_text()
    expected = {
        (verb.upper(), re.sub(r"{[^}]+}", "{}", path))
        for path, verb in re.findall(
            r'\.route\(\s*"/api/admin/([^"]+)",\s*(?:axum::routing::)?(\w+)\(', registry
        )
    }
    expected.add(("GET", "search"))
    passed = set()
    assert len(expected) >= 117

    def call(method, path, body=None, status=200):
        r = c.request(
            method,
            "/api/admin/" + path,
            json=body,
            timeout=25 if isinstance(body, dict) and "password" in body else c.timeout,
        )
        assert r.status_code == status, (method, path, r.status_code, r.text[:200])
        if status in (200, 201):
            route = re.sub(r"/(\d+|[a-f0-9]{24})(?=/|$)", "/{}", path.split("?")[0])
            route = re.sub(r"^texts/(fa|en)/[^/]+(?=/preview$|$)", "texts/{}/{}", route)
            route = re.sub(r"^lotteries/\{\}/(draw|cancel)$", "lotteries/{}/{}", route)
            route = re.sub(r"^system/crons/[^/]+", "system/crons/{}", route)
            route = re.sub(r"^install-brand/(app|admin)$", "install-brand/{}", route)
            passed.add((method, route.replace("section-media/start", "section-media/{}")))
        return r.json()

    def create(path, **values):
        return call("POST", path, values)["id"]

    def put(path, **values):
        return call("PUT", path, values)

    def delete(path):
        return call("DELETE", path)

    def get(path):
        return call("GET", path)

    call("POST", "categories", {"title": "no"}, 403)
    for path in ("discounts/bulk", "gift-codes/bulk"):
        call("POST", path, {"count": 2, "amount": 1, "value": 10}, 403)
    c.headers["x-csrf-token"] = "test"
    call("DELETE", "categories/1", status=404)
    from paurubot.worker import jobs, runner

    report_key = "migration:1:last"
    state_key = "cron:state:payments.sweep"
    assert not cache.exists(report_key, state_key)
    assert get("migration/last") == {"report": None}
    assert cache.set(report_key, json.dumps({"imported": 19}), ex=120, nx=True)
    try:
        assert get("migration/last") == {"report": {"imported": 19}}
        assert cache.set(state_key, json.dumps({"run_count": "8", "last_status": "ok"}), ex=120, nx=True)
        try:
            rows = get("system/crons")["items"]
            assert [(r["name"], r["category"], r["default_interval"], r["protected"]) for r in rows] == [
                (
                    t.name,
                    jobs.CRON_CATEGORIES.get(t.name, "system"),
                    int(t.every),
                    t.name in runner.CRON_PROTECTED,
                )
                for t in runner.PERIODIC
            ]
            tasks = {r["name"]: r for r in rows}
            sweep = tasks["payments.sweep"]
            assert sweep["run_count"] == 8 and sweep["last_status"] == "ok"
            assert not sweep["enabled"] and sweep["effective_interval"] == 120
            heartbeat = tasks["worker.heartbeat"]
            assert heartbeat["enabled"] and heartbeat["effective_interval"] == heartbeat["default_interval"]
        finally:
            cache.delete(state_key)
    finally:
        cache.delete(report_key)
    cron = "system/crons/"
    beat = cron + "worker.heartbeat"
    call("PUT", beat, {"enabled": False}, 422)
    call("PUT", beat, {"interval_seconds": 29}, 422)
    call("PUT", cron + "unknown", {}, 404)
    assert put(beat, enabled=True, reset_interval=True)["effective_interval"] == 30
    sweep_path = cron + "payments.sweep"
    assert put(sweep_path, interval_seconds=60) == dict(
        name="payments.sweep", enabled=False, effective_interval=60, custom_interval=60
    )
    assert put(sweep_path, enabled=True, reset_interval=True)["custom_interval"] is None
    assert (
        next(t for t in get("system/crons")["items"] if t["name"] == "payments.sweep")["effective_interval"]
        == 30
    )
    run_key = "cron:run_now:worker.heartbeat"
    assert not cache.exists(run_key)
    try:
        assert call("POST", beat + "/run") == {"ok": True, "name": "worker.heartbeat"}
        assert cache.get(run_key) == b"1" and 0 < cache.ttl(run_key) <= 300
    finally:
        cache.delete(run_key)
    from io import BytesIO

    from PIL import Image

    brand = "/api/admin/install-brand/app"
    assert get("install-brand/app") == {"available": True, "custom": False, "name": "", "revision": ""}
    assert c.post(brand, files={"image": ("bad.png", b"bad")}).status_code == 422
    raw = BytesIO()
    Image.new("RGBA", (64, 32), "red").save(raw, "PNG")
    upload = c.post(
        brand,
        data={"name": "  من  و   تو  "},
        files={"image": ("brand.png", raw.getvalue(), "image/png")},
        timeout=30,
    )
    assert upload.status_code == 200, upload.text[:150]
    current = upload.json()
    assert current["name"] == "من و تو" and current["custom"] and len(current["revision"]) == 16
    assert get("install-brand/app") == {"available": True, **current}
    assert not get("install-brand/admin")["custom"]
    changed = c.post(brand, data={"name": "New"}).json()
    assert changed["custom"] and changed["revision"] != current["revision"]
    assert not c.post(brand, data={"reset_icon": "true"}).json()["custom"]
    assert (
        c.post(
            "/api/admin/install-brand/admin", files={"image": ("brand.png", raw.getvalue())}, timeout=30
        ).status_code
        == 200
    )
    passed.add(("POST", "install-brand/{}"))
    file_url = "/api/admin/tickets/1/messages/1/attachment"
    internal = "/api/admin/tickets/1/messages/2/attachment"
    file_result = c.get(file_url)
    assert file_result.content == b"hello", file_result.status_code
    assert "private" in file_result.headers["cache-control"]
    assert c.get(internal).content == b"private"
    assert c.get("/api/admin/tickets/1/messages/3/attachment").status_code == 410
    assert c.get("/api/admin/tickets/999/messages/1/attachment").status_code == 404
    assert c.get("/api/admin/tickets/1/messages/999/attachment").status_code == 404
    call("GET", "desk", status=404)
    login(3)
    seller = get("desk")
    assert set(seller) == {"balance", "plans", "figures"}
    assert all(plan["title"] != "Foreign" for plan in seller["plans"])
    call("GET", "desk/expiring?days=61", status=422)
    expiring = get("desk/expiring")["items"]
    assert len(expiring) == seller["figures"]["expiring"]
    assert all(row["panel_username"] != "demo" for row in expiring)
    login(3)
    assert c.get(file_url).status_code == 404
    assert c.get(internal).status_code == 404
    assert c.get("/api/admin/tickets/2/messages/4/attachment").content == b"visible"
    assert c.get("/api/admin/tickets/2/messages/5/attachment").status_code == 404
    assert c.get("/api/admin/tickets/2/messages/1/attachment").status_code == 404
    login(1)
    reject = "payments/1/reject"
    call("POST", reject, {"reason": "a" * 201}, 422)
    call("POST", "payments/999/reject", {}, 404)
    call("POST", "payments/2/reject", {}, 409)
    login(3)
    call("POST", reject, {}, 403)
    login(1)
    denied = call("POST", reject, {"reason": "رسید نامعتبر"})["payment"]
    assert denied["status"] == "failed" and denied["review_note"] == "رسید نامعتبر"
    assert denied["failure_reason"] == "rejected" and not denied["reviewable"]
    assert "idempotency_key" not in denied and "receipt_file_id" not in denied
    call("POST", reject, {}, 409)
    assert call("GET", "payments/1/receipt", status=404)["error"] == "no_receipt"
    call("GET", "payments/999/receipt", status=404)
    batch = "payments/batch/old-receipts"
    call("POST", batch, {"ids": [], "hours": 1}, 422)
    body = {"ids": [3, 4, 5, 6, 7, 3], "hours": 24}
    assert call("POST", batch, body) == {"ids": [3]}
    assert call("POST", batch, dict(body, apply=True)) == {"ids": [3]}
    assert call("POST", batch, dict(body, apply=True)) == {"ids": []}
    approve = "payments/5/approve"
    login(3)
    call("POST", approve, status=403)
    login(1)
    call("POST", "payments/999/approve", status=404)
    approved = call("POST", approve)
    assert (
        approved["payment"]["status"] == "paid"
        and approved["payment"]["fulfilled_at"]
        and not approved["order_settled"]
    )
    assert approved["payment"]["voidable"] and "receipt_file_id" not in approved["payment"]
    call("POST", approve, status=409)
    call("POST", "payments/5/reject", {}, 409)
    challenge = "payments/9501/confirm-void"
    void = "payments/9501/void"
    payload = {"reason": "fake_receipt", "note": "  wrong   payment ", "block_card": True}
    call("POST", "payments/2/confirm-void", status=409)
    call("POST", void, {"reason": "invalid"}, 422)
    call("POST", void, payload, 428)
    first = call("POST", challenge)
    assert first["required"] and first["action"] == "payment.void" and first["phrase"] == "130"
    call("POST", void, dict(payload, confirm_token=first["token"], confirm_text="131"), 428)
    call("POST", void, dict(payload, confirm_token=first["token"], confirm_text="130"), 428)
    spent = call("POST", "payments/9502/confirm-void")
    error = call(
        "POST", "payments/9502/void", dict(payload, confirm_token=spent["token"], confirm_text="130"), 409
    )
    assert error["error"] == "void_wallet_spent", error
    token = call("POST", challenge)["token"]
    revoked = call("POST", void, dict(payload, confirm_token=token, confirm_text="۱۳۰"))
    assert revoked["order_id"] == 9501 and revoked["service_id"] == 9501 and not revoked["kept"]
    assert revoked["payment"]["status"] == "voided" and not revoked["payment"]["voidable"]
    assert revoked["payment"]["void"]["note"] == "wrong payment"
    call("POST", challenge, status=409)
    results = get("search?q=demo")["items"]
    assert [r["kind"] for r in results] == ["customer", "service", "ticket"]
    assert get("search?q=%25%25")["items"] == []
    assert call("POST", "tickets/1/note", {"text": "internal"})["id"] > 0
    assert call("POST", "tickets/1/reopen")["ticket"]["status"] == "open"
    assert call("POST", "tickets/1/reopen")["ok"]
    call("PATCH", "tickets/1", {"department_id": 9090}, 422)
    assert (
        call("PATCH", "tickets/1", {"priority": "urgent", "assigned_staff_id": 2})["ticket"]["priority"]
        == "urgent"
    )
    assert call("PATCH", "tickets/1", {"assigned_staff_id": None})["ticket"]["assigned_staff_id"] is None
    assert get("domains")["domains"][0]["host"] == "shop.test"
    panels = get("panels")["items"]
    assert [row["name"] for row in panels] == ["A", "Accounts"]
    assert panels[0]["uptime"] == {"day": 50, "week": 66.67}
    assert panels[1]["uptime"] == {"day": None, "week": None}
    assert panels[0]["has_api_token"] and panels[0]["options"] == {"allow_trials": True}
    assert "fixture_private" not in str(panels) and "password_enc" not in panels[0]
    health = get("connection")["panels"]
    assert [row["id"] for row in health] == [row["id"] for row in panels]
    assert health[0]["latency_ms"] == health[0]["latency_avg"] == 71
    assert health[0]["uptime"] == panels[0]["uptime"]
    assert [c["ok"] for c in health[0]["history"]] == [False, True, True, False]
    assert health[0]["nodes"] == [
        dict(name="edge", status="Online", ok=True, message=None),
        dict(name="7", status="unknown", ok=False, message="X" * 200),
    ]
    assert health[1]["history"] == [] and health[1]["latency_ms"] is None
    assert get("channels")["forced"][0]["title"] == "demo"
    assert get("service-claims?status=pending")["items"][0]["panel"]["name"] == "A"
    assert get("cancellations")["items"][0]["service"]["label"] == "demo"
    assert get("cancellations?status=rejected")["items"] == []
    assert get("stuck-orders")["items"][0]["amount"] == 150
    root = create("categories", title="Root")
    child = create("categories", title="Child", parent_id=root)
    call("PUT", f"categories/{root}", {"title": "cycle", "parent_id": child}, 422)
    assert put(f"categories/{child}", title="کودک", parent_id=root)["parent_id"] == root
    assert delete(f"categories/{root}")["plans_moved"] == 0
    delete(f"categories/{child}")
    loc = create("locations", title="old")
    assert put(f"locations/{loc}", title="new", flag="🇮🇷")["title"] == "new"
    assert delete(f"locations/{loc}")["deleted"]
    dep = create("ticket-departments", title="Billing")
    put(f"ticket-departments/{dep}", title="Support", log_thread_id=5)
    rep = create("canned-replies", department_id=dep, title="test", text="message")
    put(f"canned-replies/{rep}", title="test", text="next", department_id=dep)
    delete(f"ticket-departments/{dep}")
    assert get("canned-replies")["items"][0]["department_id"] is None
    delete(f"canned-replies/{rep}")
    call("POST", "contacts", {"title": "fake", "url": "ftp://example.org"}, 422)
    contact = create("contacts", title="support", url="https://example.org")
    delete(f"contacts/{contact}")
    group = create("reseller-groups", title="A", discount_percent=10, hidden_panel_ids=[1, 1])
    call(
        "PUT",
        f"reseller-groups/{group}",
        {"title": "B", "discount_percent": 5, "hidden_panel_ids": [999]},
        404,
    )
    assert put(f"reseller-groups/{group}", title="B", discount_percent=5)["discount_percent"] == 5
    for price in [100, 200, None]:
        row = put("reseller-prices", group_id=group, plan_id=1, price=price)["item"]
        assert (row["price"] if row else None) == price
    assert put("channels/forced/1", title="  test  ")["title"] == "test"
    assert put("channels/trust/1", kinds=["renew", "trial", "renew"])["kinds"] == ["renew", "trial"]
    call("PUT", "channels/trust/1", {"kinds": ["bad"]}, 422)
    delete("channels/forced/1")
    delete("channels/trust/1")
    log = put("channels/logs", topic="orders", chat_id=1)
    assert put("channels/logs", topic="orders", chat_id=2)["id"] == log["id"]
    delete("channels/logs/" + str(log["id"]))
    channel = {"chat_id": "@fixture"}
    assert call("POST", "channels/check", channel)["bot_admin"]
    call("POST", "channels/forced", {"chat_id": "@denied"}, 422)
    forced = call("POST", "channels/forced", channel)
    assert forced["url"] == "https://t.me/fixture"
    call("POST", "channels/forced", channel, 409)
    trust = call("POST", "channels/trust", dict(channel, kinds=["trial"]))
    assert call("POST", "channels/verify")["ok"] == 2
    delete(f"channels/forced/{forced['id']}")
    delete(f"channels/trust/{trust['id']}")
    setup = "channels/logs/auto-setup"
    forum = {"chat_id": -10012345}
    assert len(call("POST", setup, forum)["created"]) == 15
    assert len(call("POST", setup, forum)["skipped"]) == 15
    logs = get("channels")["logs"]
    assert call("POST", f"channels/logs/{logs[0]['id']}/test")["message_id"] == 555
    for topic in logs:
        delete(f"channels/logs/{topic['id']}")
    assert call("POST", "texts/fa/btn_buy/preview", {"value": "خرید"})["sent"]
    trial = {
        "text": "<preview>",
        "buttons": [{"action": "home"}, {"action": "buy"}, {"text": "Link", "url": "https://example.org"}],
    }
    assert call("POST", "broadcasts/test", trial) == {"sent_to": 10001}
    call("POST", "broadcasts/test", dict(trial, buttons=[{"action": "invalid"}]), 422)
    call("POST", "broadcasts/test", {"text": "offline"}, 502)
    assert get("discounts")["summary"] == dict(
        used=1, completed=1, buyers=1, sales=9000, average=9000, savings=1000, unused=0
    )
    assert get("discounts")["items"][0]["performance"] == dict(completed=1, sales=9000)
    assert get("gift-codes")["items"][0]["start_link"] == "https://t.me/demo?start=gift_TEST"
    for k in ("discounts", "gift-codes"):
        assert get(k + "/1/redemptions")["items"][0]["customer"] == "@demo"
        delete(k + "/1")
        assert get(k)["total"] == 0
    call("POST", "discounts", {"code": "bad", "value": 101}, 422)
    call("POST", "discounts", {"code": "bad", "value": 20, "plan_ids": [1234]}, 422)
    promo = {"code": "VIP", "value": 10, "plan_ids": [1, 1], "customer_telegram_id": 101}
    discount = create("discounts", **promo)
    call("POST", "discounts", {"code": "vip", "value": 25}, 409)
    out = put(f"discounts/{discount}", **promo)
    assert out["plan_ids"] == [1] and out["customer_telegram_id"] == 101 and "customer_id" not in out
    gift = create("gift-codes", code="HELLO", amount=1000, expires_at="2032-01-02T03:04:05Z")
    assert put(f"gift-codes/{gift}", code="HELLO", amount=3000)["amount"] == 3000
    for path, fields in (("discounts/bulk", {"value": 15}), ("gift-codes/bulk", {"amount": 1})):
        for invalid in ({"count": 1}, {"count": 101}, {"prefix": "!"}, {"prefix": "a" * 13}, {"max_uses": 0}):
            call("POST", path, {"count": 2, **fields, **invalid}, 422)
        gift_batch = path.startswith("gift")
        options = (
            {"new_customers_only": True, "max_uses": None}
            if gift_batch
            else {"plan_ids": [1, 1], "customer_telegram_id": 101}
        )
        result = call("POST", path, {"count": 100, "prefix": "test_", "used_count": 99, **fields, **options})
        assert len(set(result["codes"])) == 100
        assert result["codes"] == [row["code"] for row in result["items"]]
        for row in result["items"]:
            assert re.fullmatch("TEST_[A-HJ-NP-Z2-9]{8}", row["code"])
            assert row["used_count"] == 0 and "shop_id" not in row
            if gift_batch:
                assert row["max_uses"] is None and row["new_customers_only"]
            else:
                assert row["plan_ids"] == [1] and row["max_uses"] == 1 and row["customer_telegram_id"] is None
    call("POST", "discounts/bulk", {"count": 2, "value": 101}, 422)
    call("POST", "discounts/bulk", {"count": 2, "value": 1, "plan_ids": [1234]}, 422)
    assert get("broadcast-button-sets") == []
    buttons = {
        "name": "Test",
        "buttons": [{"action": "buy"}, {"text": "Support", "url": "https://example.org"}],
    }
    item = create("broadcast-button-sets", **buttons)
    call("POST", "broadcast-button-sets", buttons, 409)
    call("POST", "broadcast-button-sets", {"name": "bad", "buttons": [{"action": "fake"}]}, 422)
    assert get("broadcast-button-sets")[0]["id"] == item
    delete("broadcast-button-sets/" + item)
    assert get("broadcast-button-sets") == []
    assert get("broadcasts?limit=1")["total"] == 2
    assert get("broadcasts/1/failures")["items"] == [dict(customer_id=1, reason="blocked")]
    call("DELETE", "broadcasts/1", status=409)
    for op, state in [("pause", "paused"), ("resume", "queued"), ("cancel", "canceled")]:
        assert call("POST", "broadcasts/1/" + op)["status"] == state
        call("POST", "broadcasts/1/" + op, status=409)
    call("POST", "broadcasts/3/retry?group=both", status=404)
    call("POST", "broadcasts/2/retry?group=unknown", status=409)
    retry = call("POST", "broadcasts/2/retry?group=failed")["id"]
    call("POST", "broadcasts/2/retry?group=both", status=409)
    assert get("broadcasts")["items"][0]["audience"]["retry_of"] == 2
    call("POST", f"broadcasts/{retry}/cancel")
    delete(f"broadcasts/{retry}")
    delete("broadcasts/1")
    assert call("POST", "broadcasts/clear") == {"deleted": 1}
    assert get("broadcasts")["total"] == 0
    from paurubot.core.settings import SPECS

    settings = get("settings")["groups"]
    assert not ({"own", "backups"} & settings.keys())
    visible = {v["key"]: v for group in settings.values() for v in group}
    assert set(visible) == {k for k, s in SPECS.items() if s.group not in ("own", "backups")}
    assert visible["rialit_api_key"]["value"] == {"set": True}
    assert visible["ticket_body_max"]["value"] == 3500
    assert "secret_fixture" not in json.dumps(settings)
    fx = get("foxima/settings")
    assert fx["values"]["rialit_api_key"] == "••••••••"
    assert "secret_fixture" not in json.dumps(fx)
    path = "foxima/settings"
    changed = call(
        "PATCH",
        path,
        {
            "values": {
                "rialit_api_key": "••••••••",
                "tetraminator_api_key": "local_fixture",
                "auto_file_delivery_enabled": True,
                "unknown": True,
            }
        },
    )
    assert changed == {"updated": ["auto_file_delivery_enabled", "tetraminator_api_key"]}
    call(
        "PATCH",
        path,
        {"values": {"auto_file_delivery_enabled": False, "proxy_panel_url": "file:///tmp/test"}},
        422,
    )
    refreshed = get(path)["values"]
    assert refreshed["auto_file_delivery_enabled"] is True
    assert refreshed["tetraminator_api_key"] == "••••••••"
    assert fx["values"]["account_keyboard_layout"] == [[dict(id="back", style="none")]]
    assert get("foxima/trust-queue")["items"][0]["text"] == "آ" * 240
    assert get("foxima/telemetry")["items"][0]["action"] == "hello"
    assert get("foxima/tronado-disputes")["items"][0]["event_id"] == "local"
    assert get("foxima/disputes")["items"][0]["operators"] == []
    assert len(get("foxima/disputes?status=all")["items"]) == 2
    assert len(get("foxima/card-deposits")["items"]) == 1
    call("POST", "foxima/card-deposits/2/ignore", status=404)
    assert call("POST", "foxima/card-deposits/1/ignore") == {"ok": True}
    call("POST", "foxima/card-deposits/1/ignore", status=404)
    assert get("foxima/card-deposits")["items"] == []
    import hmac
    from concurrent.futures import ThreadPoolExecutor as SmsPool

    dispute_path = "/api/pay/foxima/tronado-dispute/1"
    signed_payload = b'{"event_id":"evt-1","dispute_id":"dis-1","order_id":"1"}'
    signature = hmac.new(b"test-signed-dispute", signed_payload, "sha256").hexdigest()
    proof = {"x-tronado-signature": "sha256=" + signature}
    assert c.post(dispute_path, content=signed_payload + b" ", headers=proof).status_code == 403
    assert c.post(dispute_path, content=signed_payload).status_code == 403

    def submit_dispute(_):
        return c.post(dispute_path, content=signed_payload, headers=proof).json()

    with SmsPool(max_workers=3) as executor:
        events = list(executor.map(submit_dispute, range(3)))
    assert events.count({"ok": True}) == 1 and events.count({"ok": True, "duplicate": True}) == 2, events
    assert get("foxima/tronado-disputes")["items"][0]["payment_id"] == 1
    hook = "/api/webhooks/panel/1"
    assert c.post(hook, json=[]).status_code == 403
    call("POST", "panels/2/webhook", status=404)
    old = call("POST", "panels/1/webhook")["secret"]
    fresh = call("POST", "panels/1/webhook")
    assert fresh["url"].endswith(hook)
    assert c.post(hook, headers={"x-webhook-secret": old}, json=[]).status_code == 403
    h = {"x-webhook-secret": fresh["secret"]}
    assert c.post(hook, headers=h, content=b"broken").status_code == 400
    assert c.post(hook, headers=h, content=b"x" * 524289).status_code == 413
    change = {"user": {"username": "demo", "status": "deleted", "used_traffic": 999999}}
    assert c.post(hook, headers=h, json=[None] * 500 + [change]).json() == dict(
        received=501, applied=0, queued=0
    )

    def hint(_):
        return c.post(hook, headers=h, json=[change, change, {"user": {"username": "unknown"}}]).json()

    with SmsPool(max_workers=3) as executor:
        assert list(executor.map(hint, range(3))) == [dict(received=3, applied=0, queued=1)] * 3
    assert get("panels")["items"][0]["webhook_enabled"]
    assert fresh["secret"] not in str(get("panels"))
    path_sms = "/api/sms/card/1"
    sms_key = "test-forwarder-123456789012345"
    sms_headers = {"x-api-key": sms_key}

    def sms(message):
        return c.post(path_sms, headers=sms_headers, json={"message": message}).json()

    assert c.post(path_sms, json={"text": "test"}).status_code == 401
    assert c.post(path_sms, data={"key": sms_key, "text": "fixture", "test": "true"}).json() == {
        "status": "test"
    }
    assert c.post(
        path_sms, headers={"authorization": "Bearer " + sms_key}, json={"msg": "برداشت ۱۲۰۰۰۰۰-"}
    ).json() == {"status": "not_deposit"}
    assert c.post(path_sms, content=b"a" * 16385).status_code == 413
    with SmsPool(max_workers=2) as pool:
        outcomes = list(pool.map(sms, ["واریز ۱٬۲۰۰٬۰۰۰ ریال"] * 2))
    assert sorted(x["status"] for x in outcomes) == ["approved", "duplicate"], outcomes
    assert sms("واریز ۱٬۲۳۰٬۰۰۰ ریال") == {"status": "ambiguous"}
    assert sms("واریز ۱٬۰۰۰٬۰۰۰ ریال") == {"status": "unmatched"}
    deposits = get("foxima/card-deposits")["items"]
    assert len(deposits) == 2
    for entry, pid, ok in zip(deposits, [9604, 9602], [False, True], strict=True):
        attach = f"foxima/card-deposits/{entry['id']}/attach"
        call("POST", attach, {"payment_id": 99999}, 404)
        result = call("POST", attach, {"payment_id": pid})
        assert result == {"ok": ok, "status": "attached" if ok else "disputed"}
        call("POST", attach, {"payment_id": 9603}, 409)
    assert sms("واریز ۱٬۲۳۰٬۰۰۰ ریال") == {"status": "duplicate"}

    call("POST", "foxima/file-rules", {"panel_id": 999}, 404)
    fid = create("foxima/file-rules", panel_id=1, extension=".txt")
    assert get("foxima/file-rules")["items"][0]["extension"] == "txt"
    assert delete(f"foxima/file-rules/{fid}") == {"deleted": fid}
    shelf = create("foxima/shelves", name="A", source_panel_id=1)
    call("POST", "foxima/shelves", {"name": "A"}, 409)
    call("POST", "foxima/shelves/maps", {"shelf_id": shelf, "category_id": 1}, 404)
    create("foxima/shelves/maps", shelf_id=shelf, category_name="A")
    assert call(
        "POST", f"foxima/shelves/{shelf}/items", {"payloads": ["sensitive_payload", " ", "test"]}
    ) == {"added": 2}
    stock = get("foxima/shelves")
    assert stock["shelves"][0]["available"] == 2 and stock["maps"][0]["shelf_id"] == shelf
    assert "sensitive_payload" not in json.dumps(stock)
    for panel in [None, 1]:
        oid = create("foxima/test-overrides", customer_id=1, panel_id=panel)
        assert create("foxima/test-overrides", customer_id=1, panel_id=panel, blocked=True) == oid
        assert get("foxima/test-overrides")["items"][0]["blocked"]
        delete(f"foxima/test-overrides/{oid}")
    call("PUT", "foxima/section-media/invalid", {"file_id": "x"}, 422)
    put("foxima/section-media/start", file_id="abc")
    put("foxima/section-media/start", file_id="xyz")
    assert get("foxima/section-media")["items"]["start"]["file_id"] == "xyz"
    delete("foxima/section-media/start")
    card = create("foxima/card-rules", card_number="1234-5678", customer_id=1, rule_kind="block")
    assert get("foxima/card-rules")["items"][0]["card_number"] == "12345678"
    delete(f"foxima/card-rules/{card}")
    from paurubot import i18n
    from paurubot.api.routes.admin.bot_links import message_variables
    from paurubot.bot.button_looks import label_keys
    from paurubot.foxima.ux import render_table_html, render_table_plain

    assert get("message-variables") == asyncio.run(message_variables(None))
    links = get("quick-links")
    assert links["bot_username"] == "demo" and any(v["start"] == "go_buy" and v["on"] for v in links["items"])
    for value in ["{name.__class__}", "{invalid}", "<b>open", "test\nline", "a" * 65]:
        call("PUT", "texts/fa/btn_buy", {"value": value}, 422)
    call("PUT", "texts/de/btn_buy", {"value": "no"}, 404)
    put("texts/fa/btn_buy", value="خرید")
    put("texts/en/btn_buy", value="Order")
    full = get("texts")
    assert [v["key"] for v in full["items"]] == i18n.keys()
    for v in full["items"]:
        k = v["key"]
        assert v["defaults"] == {lang: i18n.catalog(lang).get(k, "") for lang in i18n.LOCALES}
        assert v["variables"] == sorted(i18n.fields(v["defaults"]["fa"]))
    labels = get("button-looks")["items"]
    assert [v["key"] for v in labels] == list(label_keys())
    assert dict(key="btn_buy", fa="خرید", en="Order") in labels
    assert delete("texts/en/btn_buy")["value"] == i18n.catalog("en")["btn_buy"]
    assert call("POST", "texts/reset", {"keys": ["btn_buy", "btn_buy"]}) == {"reset": 1}
    tmp = dict(text_key="btn_buy", temporary_value="sale", original_value="test", ttl_minutes=15)
    call("POST", "foxima/temp-texts", dict(tmp, ttl_minutes=0), 422)
    tid = create("foxima/temp-texts", **tmp)
    assert create("foxima/temp-texts", **dict(tmp, original_value="overwrite", temporary_value="next")) == tid
    current = get("foxima/temp-texts")["items"][0]
    assert current["original_value"] == "test" and current["temporary_value"] == "next"
    assert call("POST", f"foxima/temp-texts/{tid}/revert") == {"reverted": tid}
    assert not get("foxima/temp-texts")["items"]
    rows = [dict(label="A & B", value="<demo>"), dict(value="سلام"), dict(label="نام"), {}]
    body = dict(rows=rows, title="Test", footer=" <footer>")
    assert call("POST", "foxima/rich-table/preview", body) == dict(
        html=render_table_html(**body), plain=render_table_plain(**body)
    )
    notice = dict(
        title="اطلاعیه",
        text="sample",
        kind="operational",
        request_key="a6dc9f7a-7b5f-45de-b1d3-68eeaf30fafc",
        starts_at="2025-01-01T04:30:00.120+03:30",
    )
    first = call("POST", "announcements", notice)["item"]
    assert first["starts_at"] == "2025-01-01T01:00:00.120000+00:00"
    assert call("POST", "announcements", dict(notice, starts_at=first["starts_at"]))["item"] == first
    call("POST", "announcements", dict(notice, text="changed"), 409)
    call("POST", "announcements", dict(notice, starts_at="2026-02-31T12:00:00Z"), 422)
    call("POST", "announcements", dict(notice, request_key=str(uuid4()), starts_at=None))
    before = get("announcements?limit=1")["next_before"]
    assert get(f"announcements?before={before}")["items"] == [first]
    revoked = call("POST", f"announcements/{first['id']}/revoke")["item"]
    assert revoked["revoked_at"] and call("POST", f"announcements/{first['id']}/revoke")["item"] == revoked
    from paurubot.core import child_features

    base = "customer-bots/feature-defaults"
    profile = "customer-bots/3/features"
    defaults = get(base)
    assert defaults["catalog"] == child_features.catalog_payload()
    assert not defaults["defaults"]["trials"]
    call("PUT", base, {"features": {"unknown": True}}, 422)
    assert put(base, features={"trials": True})["defaults"]["trials"]
    call("GET", "customer-bots/2/features", status=404)
    assert get(profile)["hard_locks"] == {"card_payments": "partner_card_always_locked"}
    changed = put(profile, overrides={"trials": False, "card_payments": True})
    assert not changed["effective"]["trials"] and not changed["effective"]["card_payments"]
    assert put(profile, overrides={"trials": None})["effective"]["trials"]
    assert call("POST", profile + "/reset")["overrides"] == {}
    net = "partner-bots/network/"
    path = net + "presets"
    assert get(path)["items"] == []
    call("DELETE", path + "/1", status=404)
    body = dict(
        name=" Silver ",
        allowed_gateways=["Card", "tonpay", " TONPAY "],
        commission_tiers=[dict(min_sales=3, percent=120), dict(min_sales=1, percent=-1)],
    )
    call("POST", path, dict(body, commission_percent=101), 422)
    preset = call("POST", path, body, 201)["preset"]
    assert preset["allowed_gateways"] == ["tonpay"] and preset["commission_tiers"] == [
        dict(min_sales=1, percent=0),
        dict(min_sales=3, percent=100),
    ]
    assert get(path)["items"] == [preset]
    call("POST", path, body, 409)
    path += f"/{preset['id']}"
    assert put(path, name="Gold")["preset"]["name"] == "Gold"
    assert delete(path)["deleted"]
    tickets = net + "tickets"
    assert get(tickets)["items"][0]["customer_name"] == "@demo"
    call("POST", tickets + "/2/close", status=404)
    call("POST", tickets + "/1/reply", {"body": " "}, 422)
    assert call("POST", tickets + "/1/reply", {"body": " hello "})["status"] == "answered"
    assert get(tickets + "/1")["messages"][0]["body"] == "hello"
    assert call("POST", tickets + "/1/close")["status"] == "closed"
    call("POST", tickets + "/1/reply", {"body": "again"}, 422)
    assert get(tickets + "?status=open")["items"] == []
    apps = net + "applications"
    assert len(get(apps)["items"]) == 1
    call("POST", apps + "/2/reject", {}, 404)
    assert call("POST", apps + "/1/reject", {"admin_note": "no"})["status"] == "rejected"
    call("POST", apps + "/1/reject", {}, 422)
    partner = "partner-bots/3"
    listing = get("partner-bots")["items"]
    assert len(listing) == 1 and listing[0]["panels"][0]["panel_name"] == "A"
    summary = get(partner)["summary"]
    assert summary == listing[0]["summary"]
    assert (
        summary["remaining_payable"] == 1000
        and summary["pending_share"] == 750
        and summary["reversed_share"] == 500
    )
    call("GET", "partner-bots/2", status=404)
    update = call(
        "PATCH",
        partner,
        {
            "min_price_per_gb": 501,
            "allowed_gateways": ["CARD", "tonpay"],
            "gateway_overrides": {
                "card": {"x": "ignored"},
                "tonpay": {"tonpay_api_key": "test", "invalid": "ignored"},
            },
        },
    )
    assert update["paused_plans"] == 1 and update["config"]["allowed_gateways"] == ["tonpay"]
    assert update["config"]["gateway_overrides"] == {"tonpay": {"tonpay_api_key": "test"}}
    binding = partner + "/panels/1"
    assert (
        call("PATCH", binding, {"allowed_group_ids": [" a "], "min_price_per_gb_override": 3000})[
            "paused_plans"
        ]
        == 1
    )
    assert call("POST", binding + "/quota", {"max_users": 10, "data_limit_bytes": 999})["max_users"] == 10
    assert call("POST", binding + "/quota", {"max_users": 0})["max_users"] is None
    call("POST", "partner-bots/2/panels/1/quota", {}, 404)
    requests = net + "payout-requests"
    assert len(get(requests)["items"]) == 3
    assert call("POST", requests + "/2/reject", {})["status"] == "rejected"
    call("POST", requests + "/2/approve", {}, 422)
    call("POST", requests + "/3/approve", {}, 422)
    from concurrent.futures import ThreadPoolExecutor

    with ThreadPoolExecutor(max_workers=2) as pool:
        results = list(pool.map(lambda _: c.post("/api/admin/" + requests + "/1/approve", json={}), range(2)))
    assert sorted(x.status_code for x in results) in ([200, 409], [200, 422]), [x.text for x in results]
    assert next(x for x in results if x.status_code == 200).json()["status"] == "paid"
    passed.add(("POST", requests + "/{}/approve"))
    call("POST", requests + "/1/approve", {}, 422)
    call("POST", partner + "/payouts", {"amount": 801}, 422)
    assert call("POST", partner + "/payouts", {"amount": 800})["summary"]["remaining_payable"] == 0
    assert len(get(partner)["payouts"]) == 2
    board = get(net + "leaderboard")
    assert board["totals"] == dict(
        partners_count=1,
        gross_30d=10000,
        net_parent_30d=8250,
        unpaid_available=0,
        unpaid_pending=750,
        risk_count=1,
        pending_applications=0,
        pending_payout_requests=1,
        open_partner_tickets=0,
    )
    assert board["items"][0]["risks"] == ["panel_quota_80"] and board["items"][0]["refund_rate"] == 33.3
    path = "lotteries"
    assert get(path)["items"][0]["tickets"] == 5
    call("GET", "lotteries/2/standings", status=404)
    call("GET", "lotteries/1/standings?limit=0", status=422)
    assert get("lotteries/1/standings")["items"][0]["username"] == "demo"
    assert get("lotteries/1/standings?offset=1") == {"items": [], "total": 1}
    base = dict(
        title="test", prize="reward", starts_at="2020-01-01T00:00:00Z", ends_at="2099-01-01T00:00:00Z"
    )
    call("POST", path, dict(base, mode="points"), 422)
    call("POST", path, dict(base, ends_at=base["starts_at"]), 422)
    service = dict(kind="service", days=30, value=10, panel_id=1)
    call("PUT", "lotteries/1/prizes", {"prizes": [dict(service, panel_id=999)]}, 422)
    assert put("lotteries/1/prizes", prizes=[service])["winners"] == 1
    queued = call("POST", "lotteries/1/draw")["result"]["awards"][0]
    assert queued["status"] == "queued" and queued["order_id"]

    call("PUT", "lotteries/1/prizes", {"prizes": [service]}, 409)
    lid = create(
        path, **base, mode="points", points_per=1000, pick="top", prizes=[dict(kind="wallet", value=77)]
    )
    assert get(f"lotteries/{lid}/standings")["items"][0]["points"] == 9
    with ThreadPoolExecutor(max_workers=2) as pool:
        draws = list(pool.map(lambda _: c.post(f"/api/admin/lotteries/{lid}/draw"), range(2)))
    assert sorted(d.status_code for d in draws) == [200, 409], [d.text for d in draws]
    assert get(path)["items"][0]["awards"][0]["status"] == "paid"
    other = create(path, **base, mode="purchases")
    assert get(f"lotteries/{other}/standings")["items"][0]["points"] == 1
    assert call("POST", f"lotteries/{other}/cancel")["status"] == "canceled"
    call("POST", f"lotteries/{other}/draw", status=409)
    for kind, n in {
        "all": 1,
        "buyers": 1,
        "active": 1,
        "never_bought": 0,
        "account_buyers": 0,
        "inactive": 1,
        "resellers": 0,
    }.items():
        extra = {"all": 2, "resellers": 2, "buyers": 1, "never_bought": 1, "inactive": 1}.get(kind, 0)
        assert get(f"tools/gift?audience={kind}") == {"count": n + extra}, kind
        assert get(f"broadcasts/audience?kind={kind}") == {"reachable": n}
    assert get("broadcasts/targeted/audience?kind=panel&panel_id=1") == {"reachable": 1}
    assert get("broadcasts/targeted/audience?kind=panel&panel_id=2") == {"reachable": 0}
    assert get("broadcasts/targeted/audience?kind=idle&idle_days=5") == {"reachable": 0}
    call("POST", "broadcasts/targeted", dict(kind="panel", panel_id=2, text="foreign"), 422)
    call("POST", "broadcasts/targeted", dict(kind="all", buyers_only=True, text="conflict"), 422)
    call("POST", "broadcasts", dict(scheduled_at="2000-01-01T00:00:00Z", text="past"), 422)
    assert call("POST", "broadcasts", dict(text="hello"))["status"] == "queued"
    later = (datetime.now(UTC) + timedelta(days=1)).isoformat()
    out = call(
        "POST",
        "broadcasts/targeted",
        dict(kind="idle", idle_days=5, pin=True, pin_hours=2, text="hello", scheduled_at=later),
    )
    assert out["scheduled_at"] == later and out["audience"]["pin_hours"] == 2
    call("POST", "tools/gift", dict(amount=999, audience="all"), 422)
    assert len(call("POST", "tools/gift", dict(amount=2000, audience="buyers"))["batch"]) == 12
    assert call("POST", "tools/unpin-all") == {"ok": True}
    assert get("tools/trial-reset/preview") == {"all": 2, "generation": 1, "non_buyers": 1}
    assert call("POST", "tools/trial-reset", {"scope": "non_buyers"})["reset_count"] == 1
    assert get("tools/trial-reset/preview")["non_buyers"] == 0
    assert call("POST", "tools/trial-reset")["generation"] == 2
    assert call("POST", "tools/trial-reset", {})["generation"] == 3
    assert get("tools/reseller-ranking?days=0")["items"][0]["revenue"] == 500
    call("POST", "tools/plan-prices", {"percent": 0}, 422)
    assert call("POST", "tools/plan-prices", {"percent": 10}) == {"plans": 1}
    call("GET", "tools/service-gift?panel_id=2", status=404)
    assert get("tools/service-gift") == {"count": 1, "limit": 1000}
    for mode in ("days", "gb"):
        assert call("POST", "tools/service-gift", dict(mode=mode, value=2, panel_id=1))["queued"] == 1
    call("DELETE", "customers/1", status=409)
    call("DELETE", "customers/2", status=404)
    new = dict(telegram_id=142535, username="@person", first_name="نام")
    customer = create("customers", **new)
    call("POST", "customers", new, 409)
    path = f"customers/{customer}/ban"
    call("POST", "customers/2/ban", dict(banned=True), 404)
    out = call("POST", path, dict(banned=True, reason="demo"))["customer"]
    assert out["username"] == "person" and out["ban_reason"] == "demo" and out["is_banned"]
    ids = [customer, 2, customer]
    for action in ("tag", "tag", "unban"):
        assert call("POST", "customers/bulk", dict(ids=ids, action=action, tag="VIP")) == {"updated": 1}
    out = call("POST", path, dict(banned=False))["customer"]
    assert out["tags"] == ["VIP"] and out["ban_reason"] is None
    assert (
        call("POST", "customers/bulk", dict(ids=ids, action="message", text="demo", reply=True))["queued"]
        == 1
    )
    assert delete(f"customers/{customer}")["ok"]
    for banned in (True, True, False):
        assert call("POST", "customers/1/ban", dict(banned=banned))["customer"]["is_banned"] == banned
    adjust = "customers/3/adjust"
    payload = dict(delta=12000, memo="manual", request_id="fixed")
    call("POST", "customers/2/adjust", payload, 404)
    for _ in range(2):
        assert call("POST", adjust, payload) == dict(balance=12000)
    call("POST", adjust, dict(payload, delta=8000), 409)
    call("POST", adjust, dict(payload, delta=-12001, request_id="negative"), 400)
    assert call("POST", adjust, dict(payload, delta=-100, request_id="spend", notify=False)) == dict(
        balance=11900
    )
    for oid in (1, 998):
        call("POST", f"orders/{oid}/retry", status=409)
        call("POST", f"orders/{oid}/mark-delivered", {"note": "no"}, 409)
    call("POST", "orders/3/retry", status=404)
    assert call("POST", "orders/999/retry")["order"]["status"] == "paid"
    done = call("POST", "orders/999/mark-delivered", dict(note="ok"))["order"]
    assert done["completed_at"] and done["status"] == "completed"
    call("POST", "orders/999/mark-delivered", dict(note="ok"), 409)
    refund = "orders/2/refund"
    challenge = "orders/2/confirm-refund"
    login(3)
    call("POST", challenge, status=403)
    login(1)
    call("POST", "orders/3/confirm-refund", status=404)
    call("POST", refund, status=428)
    first = call("POST", challenge)
    assert first["phrase"] == "150" and first["required"] and first["expires_in"] == 300
    call("POST", refund, dict(confirm_token=first["token"], confirm_text="151"), 428)
    call("POST", refund, dict(confirm_token=first["token"], confirm_text="150"), 428)
    token = call("POST", challenge)["token"]
    result = call("POST", refund, dict(confirm_token=token, confirm_text="۱۵۰"))["order"]
    assert result["status"] == "refunded" and result["amount"] == 150
    call("POST", refund, dict(confirm_token=token, confirm_text="150"), 409)
    call("POST", challenge, status=409)
    manual = "resellers/1/billing/bill-now"
    settle = "resellers/1/billing/settle"
    suspend = "resellers/1/suspend"
    call("POST", "my/billing/settle", status=404)
    call("POST", "resellers/2/billing/bill-now", status=422)
    call("POST", "resellers/999/billing/settle", status=404)
    assert call("POST", suspend, dict(suspended=True)) == {"ok": True, "services": 0}
    assert call("POST", suspend, dict(suspended=True))["services"] == 0
    login(3)
    call("POST", manual, status=403)
    call("POST", settle, status=403)
    call("POST", suspend, dict(suspended=False), 403)
    cleared = call("POST", "my/billing/settle?profile_id=2")
    assert cleared["charged"] == 75 and cleared["debt"] == 0 and not cleared["resumed"]
    assert cleared["suspended_at"] is not None
    login(1)
    assert call("POST", settle)["charged"] == 0
    assert call("POST", suspend, dict(suspended=False))["ok"]
    billed = call("POST", manual)
    assert billed["billed"] and billed["amount"] == billed["charged"] == 61 and billed["debt"] == 0
    assert billed["items"][0]["used_bytes"] == 536870912
    repeated = call("POST", manual)
    assert not repeated["billed"] and repeated["charged"] == 0
    profile = dict(customer_id=4, parent_id=1, discount_override=0)
    call("PUT", "resellers", dict(profile, permissions=["staff.manage"]), 422)
    call("PUT", "resellers", dict(profile, parent_id=2), 422)
    call("PUT", "resellers", dict(profile, billing_mode="hourly"), 422)
    call("PUT", "resellers", dict(profile, discount_override=10), 422)
    call("PUT", "resellers", dict(profile, customer_id=2), 404)
    assert put("resellers", **profile, billing_mode="hourly", hourly_price=1)["last_billed_at"]
    assert put("resellers", **profile)["id"] == 2
    decision = "reseller-applications/2"
    call("POST", decision, dict(approve=True), 422)
    assert call("POST", decision, dict(approve=True, group_id=group))["ok"]
    call("POST", decision, dict(approve=False), 409)
    assert call("POST", "reseller-applications/1", dict(approve=False))["ok"]
    login(3)
    sub = "sub-resellers"
    call("POST", sub, dict(telegram_id=999999, discount_percent=0), 404)
    call("POST", sub, dict(telegram_id=103, discount_percent=0), 422)
    call("POST", sub, dict(telegram_id=105, discount_percent=10), 422)
    call("PUT", sub + "/1", dict(discount_percent=0), 404)
    child = call("POST", sub, dict(telegram_id=105, discount_percent=0))
    call("POST", sub, dict(telegram_id=105, discount_percent=0), 422)
    assert not put(sub + "/" + str(child["id"]), discount_percent=0, is_active=False)["is_active"]
    login(1)
    reports = {key: get("reports/" + key) for key in ("sales", "top-customers", "funnel")}
    assert reports["sales"]["totals"] == dict(orders=3, amount=9600)
    assert reports["top-customers"]["items"][0]["spent"] == 9000
    assert reports["funnel"]["steps"][3] == dict(key="first_purchase", count=2)
    reports["referrals"] = get("referrals/leaderboard")
    reports["ranking"] = get("tools/reseller-ranking")
    call("GET", "reports/sales?start=2025-02-29", status=422)
    call("GET", "reports/sales?start=2026-01-02&end=2026-01-01", status=422)
    call("GET", "reports/sales?start=2023-01-01&end=2026-01-01", status=422)
    call("GET", "reports/top-customers?limit=101", status=422)
    csv = c.get("/api/admin/reports/sales.csv")
    assert csv.status_code == 200 and csv.content.startswith(b"\xef\xbb\xbfday,orders,amount\r\n")
    reports["csv"] = csv.content
    passed.add(("GET", "reports/sales.csv"))
    from paurubot.api.routes.admin.accounts import AccountPlanBody
    from paurubot.api.routes.admin.catalog import PlanBody

    plan = dict(
        title="سرویس",
        price=5000,
        days=30,
        data_gb=25,
        panel_id=1,
        button_style=dict(emoji="🎁", badge="new", style="primary"),
        panel_options=dict(group_ids=[3, 4], limit_ip=0),
        addons=dict(extras=False, extra_day_price=0),
    )
    call("POST", "plans", dict(plan, panel_id=2), 404)
    call("POST", "plans", dict(plan, panel_id=None), 422)
    call("POST", "plans", dict(plan, delivery="stock"), 422)
    call("POST", "plans", dict(plan, panel_options={"group": "bad&group"}), 422)
    call("POST", "plans", dict(plan, username_prefix="Invalid"), 422)
    call("POST", "plans/2/clone", status=404)
    call("DELETE", "plans/2", status=404)
    pid = create("plans", **plan, shop_id=2)
    assert put(f"plans/{pid}", **plan) == dict(PlanBody(**plan).values(), id=pid)
    clone = call("POST", f"plans/{pid}/clone")
    assert clone == dict(PlanBody(**plan).values(), id=clone["id"], title="سرویس (2)", is_active=False)
    assert not delete(f"plans/{pid}")["is_active"]
    account = dict(
        title="اکانت",
        role_id=1,
        panel_id=3,
        price=4000,
        renew_packages_enabled=True,
        renew_packages=[dict(days=5, gb=10, price=5000, users=0)],
    )
    call("GET", "account-plans/roles/1", status=422)
    call("GET", "account-plans/roles/2", status=404)
    for path in ("panels/2/options", "plans/panel-options/2", "panels/2/admins"):
        call("GET", path, status=404)
    assert get("panels/3/options") == {"ok": True, "options": [{"id": "7", "title": "East"}]}
    assert get("plans/panel-options/1") == {
        "kind": "marzban",
        "ok": True,
        "options": [{"id": "vless:east", "title": "vless · east"}],
    }
    assert get("panels/3/admins") == {
        "total": 3,
        "admins": [
            {"username": "alice", "users": 2},
            {"username": "bob", "users": 1},
            {"username": "unused", "users": 0},
        ],
    }
    for action in ("check", "test"):
        call("POST", f"panels/2/{action}", {}, 404)
    tested = call("POST", "panels/1/test", {})
    assert tested["ok"] and tested["version"] == "local" and tested["users"] == 4, tested
    assert tested["options"] == [{"id": "vless:east", "title": "vless · east"}]
    checked = call("POST", "panels/3/check", {})
    assert checked["check"]["ok"] and checked["check"]["latency_ms"] >= 0, checked
    assert checked["uptime"] == {"day": 100, "week": 100}
    assert checked["stats"]["cpu_percent"] == 100 and checked["stats"]["mem_used"] == 555
    assert checked["stats"]["admin"]["max_users"] == 20
    assert checked["stats"]["nodes"][0]["cpu_percent"] == 12.5
    assert "omit" not in str(checked) and "password_enc" not in str(checked)
    roles = get("account-plans/roles/3")
    assert roles == {"ok": False, "roles": [], "error": "panel_unavailable"}
    call("POST", "account-plans", dict(account, panel_id=1), 422)
    call("POST", "account-plans", dict(account, panel_id=2), 404)
    call("POST", "account-plans", dict(account, days_min=7, days_max=5), 422)
    call("POST", "account-plans", dict(account, renew_packages=[{"days": True, "price": 0, "gb": 10}]), 422)
    aid = create("account-plans", **account)
    account.update(renew_mode="extend_carry", max_users=30)
    assert put(f"account-plans/{aid}", **account) == dict(
        AccountPlanBody(**account).model_dump(mode="json"), id=aid
    )
    assert not delete(f"account-plans/{aid}")["is_active"]
    call("GET", "plans/1/stock", status=409)
    call("GET", "stock/2", status=404)
    call("DELETE", "stock/1", status=409)
    assert get("stock/1") == dict(id=1, status="sold", payload="legacy")
    lid_stock = create("locations", title="manual")
    ready = create(
        "plans", **dict(plan, panel_id=None, delivery="stock", location_id=lid_stock, is_active=False)
    )
    url = f"plans/{ready}/stock"
    call("POST", url, {"text": "a\n" * 2001}, 422)
    contents = "کارت تست"
    out = call(
        "POST", url, dict(text=contents + "\n" + contents + "\n" + "x" * 70000 + "\n" + "y" * 40, note="test")
    )
    assert out == dict(added=2, duplicates=1, too_long=1), out
    assert call("POST", url, dict(text=contents))["duplicates"] == 1
    stock = get(url + "?status=available")
    assert stock["counts"] == dict(available=2, disabled=0, reserved=0, sold=0)
    long_item, item = stock["items"]
    assert long_item["preview"] == "y" * 24 + "…" + "y" * 6
    assert get(f"stock/{item['id']}")["payload"] == contents
    assert delete(f"stock/{long_item['id']}") == {"ok": True}
    assert get(url)["counts"]["available"] == 1
    manual = "manual-sales"
    path = manual + "/import"
    payload = dict(plan_id=ready, name="بسته", parts=[{"text": contents}])
    assert call("POST", path, payload) == dict(added=0, duplicates=1)
    call("POST", path, dict(payload, parts=[dict(filename="../x.txt", data="QQ==")]), 422)
    call(
        "POST",
        path,
        dict(payload, parts=[dict(text="abc", subscription_url="https://u:pw@example.org")]),
        422,
    )
    parts = [
        dict(text="سرویس", subscription_url="https://example.test/1"),
        dict(data="AQI=", filename="file.conf", as_file=True),
    ]
    assert call("POST", path, dict(payload, mode="bundle", parts=parts))["added"] == 1
    assert call("POST", path, dict(payload, mode="bundle", parts=parts[::-1]))["duplicates"] == 1
    bundle = get(manual + "?search=بسته")["items"][0]
    assert bundle["parts"] == 2
    iid = bundle["id"]
    details = get(f"manual-sales/{iid}/content")
    from paurubot.core.manual_stock import Part

    assert details["parts"] == [Part(**x).model_dump() for x in parts]
    assert call("POST", path, dict(payload, mode="bulk", parts=parts))["added"] == 2
    call("POST", manual + "/bulk", dict(ids=[iid, 1], action="delete"), 409)
    call("POST", manual + "/bulk", dict(ids=[iid, 2], action="disable"), 404)
    for action in ("disable", "enable", "delete"):
        assert call("POST", manual + "/bulk", dict(ids=[iid, iid], action=action)) == dict(changed=1)
    call("GET", f"manual-sales/{iid}/content", status=404)
    call("PUT", "manual-sales/mapping/1", dict(stock_plan_id=ready), 422)
    put(f"plans/{ready}", **dict(plan, panel_id=None, delivery="stock", location_id=lid_stock))
    assert put("manual-sales/mapping/1", stock_plan_id=ready) == {"ok": True}
    assert put("manual-sales/mapping/1", stock_plan_id=None) == {"ok": True}
    delete(f"plans/{ready}")
    for enabled in (True, False):
        assert put("manual-sales/national/1", enabled=enabled) == dict(enabled=enabled)
    assert get(manual + "?offset=100")["items"] == []
    assert get(manual + "?search=%25")["total"] == 0
    subject = dict(subject="Internal support", text="help")
    call("POST", "tickets", subject, 404)
    login(3)
    call("POST", "tickets/1/reply", {"text": "foreign"}, 404)
    call("POST", "tickets/1/close", status=404)
    call("POST", "tickets/2/reply", {"text": "closed"}, 409)
    call("POST", "tickets", dict(subject, department_id=99999), 409)
    opened = [call("POST", "tickets", subject)["id"] for _ in range(3)]
    call("POST", "tickets", subject, 409)
    first, second, third = opened
    assert call("POST", f"tickets/{first}/reply", {"text": "follow up"})["ok"]
    call("POST", f"tickets/{first}/resolve", {"reason": "forbidden"}, 404)
    assert call("POST", f"tickets/{third}/close")["ok"]
    login(1)
    assert call("POST", f"tickets/{first}/reply", {"text": "answer"})["ok"]
    assert (
        c.post(
            f"/api/admin/tickets/{first}/attachments",
            headers={"content-type": "application/octet-stream"},
            content=b"x",
        ).status_code
        == 415
    )
    upload = c.post(
        f"/api/admin/tickets/{first}/attachments",
        headers={"content-type": "text/plain", "x-ticket-caption": "hello%20world"},
        content=b"support file",
    )
    assert upload.status_code == 200, upload.text
    passed.add(("POST", "tickets/{}/attachments"))
    attachment = upload.json()
    assert attachment["ticket"]["status"] == "answered"
    assert (
        c.get(f"/api/admin/tickets/{first}/messages/{attachment['id']}/attachment").content == b"support file"
    )
    path = f"tickets/{second}/resolve"
    for invalid in [
        {},
        {"reason": " "},
        {"duplicate_of": second},
        {"duplicate_of": 1},
        {"duplicate_of": third},
    ]:
        call("POST", path, invalid, 409)
    assert call("POST", path, {"duplicate_of": first})["ok"]
    call("POST", path, {"reason": "again"}, 409)
    assert call("POST", f"tickets/{first}/resolve", {"reason": "completed"})["ok"]
    for _ in range(2):
        assert call("POST", "tickets/1/close")["ok"]
    call("POST", "domains", {"host": "localhost"}, 422)
    domain = call("POST", "domains", {"host": "HTTPS://Sub.Example.COM/links"})
    assert domain["host"] == "sub.example.com" and domain["status"] == "pending"
    call("POST", "domains", {"host": "sub.example.com"}, 409)
    call("PUT", "domains/links", {"domain_id": domain["id"]}, 409)
    assert put("domains/links", domain_id=None)["ok"]
    assert delete(f"domains/{domain['id']}")["ok"]
    call("DELETE", f"domains/{domain['id']}", status=404)
    bot_path = "resellers/1/bot"

    def disconnected(path):
        status = get(path + "/webhook")
        assert status["error"] == "bot_not_connected" and not status["matches"] and not status["ok"], status
        assert call("POST", path + "/webhook/repoint") == status

    disconnected("partner-bots/3")
    own = "customers/6/own-bot"
    disconnected(own)
    assert get("customers/1/own-bot")["bot"] is None
    own_info = get(own)
    assert own_info["bot"]["shop_id"] == 5 and not own_info["bot"]["connected"]
    assert "password_enc" not in str(own_info)
    admins = own + "/admins"
    call("POST", admins, {"telegram_id": 0}, 422)
    for tg in (106, 201, 202, 203):
        added = call("POST", admins, {"telegram_id": tg})["bot"]
    assert [a["telegram_id"] for a in added["admins"]] == [106, 201, 202, 203]
    assert added["admins"][0]["owner"]
    call("POST", admins, {"telegram_id": 201}, 409)
    call("POST", admins, {"telegram_id": 204}, 422)
    call("DELETE", admins + "/106", status=422)
    assert len(delete(admins + "/201")["bot"]["admins"]) == 3
    call("DELETE", admins + "/201", status=404)
    assert len(call("POST", admins, {"telegram_id": 201})["bot"]["admins"]) == 4
    for hold in (True, False):
        assert call("POST", own + "/hold", {"hold": hold})["bot"]["hold"] is hold
    from datetime import datetime as expiry_datetime

    expiry = own + "/expiry"
    for invalid in [0, -1, 3651, True]:
        call("POST", expiry, {"days": invalid}, 422)
    call("POST", "customers/1/own-bot/expiry", {"days": 1}, 404)
    start = call("POST", expiry, {"days": 3})["bot"]["expires_at"]
    end = call("POST", expiry, {"days": 2})["bot"]["expires_at"]
    assert (expiry_datetime.fromisoformat(end) - expiry_datetime.fromisoformat(start)).days == 2
    assert call("POST", expiry, {"days": None})["bot"]["expires_at"] is None
    assert get(own)["bot"]["paused"] == "expired"
    call("POST", own + "/hold", {}, 422)
    call("POST", "customers/2/message", {"text": "foreign"}, 404)
    call("POST", "customers/1/message", {"text": ""}, 422)
    assert call("POST", "customers/1/message", {"text": "<test> & test"}) == {"ok": True}
    notice = "partner-bots/network/broadcast-owners"
    call("POST", notice, {"text": "test", "kind_filter": "invalid"}, 422)
    for audience, count in (("partner", 1), ("own", 1), ("reseller", 1), ("all", 3)):
        result = call("POST", notice, {"text": "offline", "kind_filter": audience})
        assert result == {"sent": 0, "targeted": count, "failed": count}, result
    assert not delete(own)["bot"]["connected"]
    call("GET", own + "/webhook", status=422)
    disconnected(bot_path)
    call("GET", "partner-bots/4/webhook", status=404)
    call("GET", "customers/1/own-bot/webhook", status=404)
    login(3)
    disconnected("my-bot")
    call("GET", own, status=403)
    call("POST", bot_path + "/webhook/repoint", status=403)
    login(1)
    bot = get(bot_path)
    assert bot["shop_id"] == 4 and "bot_token_enc" not in bot and "bot_enabled" in bot["settings"], bot
    assert call("POST", bot_path + "/stop")["blocked"]
    login(3)
    call("GET", bot_path, status=403)
    call("POST", "domains", {"host": "other.example.com"}, 403)
    call("GET", "my-bot/webhook", status=422)
    assert get("my-bot")["blocked"]
    assert delete("my-bot")["blocked"]
    login(1)
    allowed = call("POST", bot_path + "/allow")
    assert not allowed["blocked"] and not allowed["connected"] and allowed["status"] == "suspended"
    seed = "0123456789abcdef01234567"
    lookup = f"partner-bots/installs/{seed}"
    cache.set("install:" + seed, json.dumps({"owner": "shop:2"}), ex=60)
    try:
        call("GET", lookup, status=404)
        cache.set("install:" + seed, json.dumps({"owner": "shop:1", "percent": 75}), ex=60)
        assert get(lookup)["percent"] == 75
    finally:
        cache.delete("install:" + seed)
    cache.set("mark:home:smoke67", "1", ex=60)
    cache.set("mark:other:smoke67", "1", ex=60)
    try:
        assert call("POST", "system/maintenance/clear-cache")["redis_keys"] >= 1
        assert not cache.exists("mark:home:smoke67") and cache.exists("mark:other:smoke67")
    finally:
        cache.delete("mark:home:smoke67", "mark:other:smoke67")
    clones = "partner-bots/3/clone-plans"
    call("POST", clones, {"limit": 51}, 422)
    call("POST", "partner-bots/2/clone-plans", {}, 404)
    copied = call("POST", clones, {})
    assert copied["cloned"] >= 1, copied
    assert call("POST", clones, {})["cloned"] == 0
    staff_body = dict(username="Smoke.Helper", role="support", telegram_id=89123)
    login(3)
    call("POST", "staff", staff_body, 403)
    login(1)
    call("POST", "staff", dict(staff_body, role="owner"), 422)
    call("POST", "staff", dict(staff_body, role="reseller"), 422)
    call("PATCH", "staff/1", {"is_active": False}, 422)
    helper = call("POST", "staff", staff_body)
    sid = helper["id"]
    call("POST", "staff", dict(staff_body, username="smoke.helper", telegram_id=89124), 409)
    path = f"staff/{sid}"
    index = f"staff_sessions:{sid}"
    session = "session:" + "e" * 64
    cache.set(
        session,
        json.dumps(
            dict(staff_id=sid, shop_id=1, session_version=1, created_at=1, ip="127.0.0.1", csrf="test")
        ),
        ex=120,
    )
    cache.sadd(index, session)
    try:
        assert call("PATCH", path, {"display_name": "Helper"})["display_name"] == "Helper"
        assert cache.exists(session)
        updated = call("PATCH", path, {"role": "finance", "password": "random-fixture-only"})
        assert updated["role"] == "finance" and "password_hash" not in updated
        assert not cache.exists(session)
        assert not call("PATCH", path, {"is_active": False})["is_active"]
    finally:
        cache.delete(session, index)
    from paurubot.api.routes.admin.system import LOOK_FIELDS, _portable

    saved = get("settings/export")
    assert set(saved["settings"]) == {k for k in SPECS if _portable(k)}
    assert saved["format"] == "paurubot-settings" and "secret_fixture" not in json.dumps(saved)
    look = get("settings/export?appearance=true")
    assert look["settings"] == {k: v for k, v in saved["settings"].items() if k in LOOK_FIELDS}
    assert look["texts"] == saved["texts"]
    schedule = dict(enabled=True, every_hours=48, hour=3, keep=11, telegram=False)
    call("PUT", "backups/schedule", dict(schedule, every_hours=25), 422)
    changed = call("PUT", "backups/schedule", schedule)["schedule"]
    assert schedule.items() <= changed.items()
    assert get("backups")["schedule"] == changed
    # Exercise only an empty local updater namespace, with no host agent attached.
    assert not list(cache.scan_iter("updater:*"))
    assert not get("updates")["agent_online"]
    call("POST", "updates", {"action": "update"}, 409)
    state = {
        "updater:heartbeat": int(datetime.now(UTC).timestamp()),
        "updater:version": "v1.0.0-beta.2",
        "updater:channel": "beta",
        "updater:latest": "v1.0.0-beta.11",
    }
    try:
        for key, value in state.items():
            assert cache.set(key, value, ex=50, nx=True)
        assert get("updates")["update_available"]
        call("POST", "updates", {"action": "rollback"}, 409)
        call("POST", "updates", {"action": "update", "version": "invalid"}, 409)
        update = {"action": "update", "channel": "beta", "version": state["updater:latest"]}
        assert call("POST", "updates", update) == {"requested": update}
        assert b'"action": "update"' in cache.get("updater:request")
        assert get("updates")["pending"] == update
        call("POST", "updates", update, 409)
        assert call("DELETE", "updates") == {"canceled": True}
        assert call("DELETE", "updates") == {"canceled": False}
    finally:
        cache.delete(*state, "updater:request")
    assert call("POST", "backups") == {"queued": True}
    paths = [f"backups/paurubot-20261010-11111{i}.pbak" for i in range(4)]
    assert len(get("backups")["items"]) == 3
    login(3)
    call("GET", paths[2], status=403)
    call("DELETE", paths[2], status=403)
    login(1)
    verified = call("POST", paths[0] + "/verify")
    assert verified["ok"] and verified["master_key_included"] and verified["objects"] > 0
    passed.add(("POST", "backups/{}/verify"))
    for bad in paths[1:]:
        call("POST", bad + "/verify", status=422)
    for protected in paths[:2]:
        call("DELETE", protected, status=409)
    call("DELETE", "backups/invalid", status=422)
    call("GET", paths[3], status=404)
    call("DELETE", paths[3], status=404)
    response = c.get("/api/admin/" + paths[2])
    assert response.status_code == 200 and response.content == b"fixture" * 65536
    assert response.headers["cache-control"] == "no-store"
    assert paths[2].split("/")[-1] in response.headers["content-disposition"]
    passed.add(("GET", "backups/{}"))
    assert delete(paths[2]) == {"deleted": paths[2].split("/")[-1]}
    passed.add(("DELETE", "backups/{}"))
    call("GET", paths[2], status=404)
    assert len(get("backups")["items"]) == 2
    tg = "backups/telegram"
    call("PUT", tg, {"bot_token": "wrong"}, 422)
    fake = "123456:" + "X" * 32
    assert put(tg, bot_token=fake, chat_ids=[-123]) == dict(bot=True, chat_ids=[-123])
    assert put(tg, chat_ids=[123]) == get(tg) == dict(bot=True, chat_ids=[123])
    assert put(tg, bot_token="") == dict(bot=False, chat_ids=[])
    call("POST", "settlements", dict(provider="no_provider", amount=123), 422)
    call("POST", "settlements", dict(provider="card", amount=0), 422)
    payment = create("settlements", provider="card", amount=123, reference="smoke-bank")
    current = c.get("/api/admin/settlements").json()["items"][0]
    assert current["id"] == payment and current["amount"] == 123 and current["staff_id"] == 1
    reports["customers"] = {cid: get(f"customers/{cid}") for cid in (1, 3, 4)}
    assert reports["customers"][3]["balance"] == 11900 - 75 - 61
    call("GET", "customers/2", status=404)
    reports["bots"] = get("customer-bots")
    reports["logs"] = get("customer-bots/3/logs")
    assert get("customer-bots/4/logs?category=errors&q=TIMEOUT")["items"][0]["meta"]["payload"] == {
        "private": "hidden"
    }
    call("GET", "customer-bots/2/logs", status=404)
    call("GET", "my-bot/logs", status=403)
    call("GET", "my/billing", status=404)
    call("GET", "resellers/999999/billing", status=404)
    reports["resellers"] = get("resellers")
    reports["staff_hub"] = get("resellers/1/hub")
    call("GET", "my/hub", status=404)
    login(3)
    call("GET", "migration/last", status=403)
    call("GET", "system/crons", status=403)
    call("GET", "resellers", status=403)
    call("GET", "resellers/1/hub", status=403)
    reports["own_hub"] = get("my/hub")
    reports["subs"] = get("sub-resellers")
    assert len(reports["subs"]["items"]) == 2
    login(1)
    reports["billing"] = get("resellers/1/billing")
    assert len(reports["billing"]["items"]) == 100
    for endpoint in ("resellers/1/billing.csv", "my/billing.csv"):
        if endpoint.startswith("my"):
            login(3)
            call("GET", "resellers/1/billing", status=403)
            assert get("my/billing?profile_id=2") == reports["billing"]
        export = c.get("/api/admin/" + endpoint)
        assert export.status_code == 200 and len(export.content.splitlines()) == 501
        assert export.headers["content-disposition"] == 'attachment; filename="reseller-1-billing.csv"'
        assert reports.setdefault("billing_csv", export.content) == export.content
        passed.add(("GET", endpoint.replace("/1/", "/{}/")))
    login(1)
    for endpoint in ("customer-bots/3/logs.csv", "my-bot/logs.csv"):
        if endpoint.startswith("my"):
            login(3)
            call("GET", "customer-bots/3/logs", status=403)
            reports["mine"] = get("my-bot/logs")
            assert reports["mine"]["items"]
            assert all("payload" not in (entry["meta"] or {}) for entry in reports["mine"]["items"])
        export = c.get("/api/admin/" + endpoint)
        assert export.status_code == 200 and export.content.startswith(b"\xef\xbb\xbfat,category")
        reports[endpoint] = export.content
        passed.add(("GET", endpoint.replace("/3/", "/{}/")))
    login(1)
    from paurubot.foxima.pricing import preview_bulk_price

    logs = "foxima/logs"
    read = logs + "/read?filename="
    bulk = "foxima/bulk-price"
    dispute = "foxima/disputes/1/resolve"
    login(3)
    call("GET", logs, status=403)
    call("POST", bulk, dict(delta=1), 403)
    call("POST", dispute, {}, 403)
    login(1)
    assert [f["name"] for f in get(logs)["files"]] == ["app.log"]
    for bad in ["../app.log", "linked.log", "absent.log", "invalid.env"]:
        call("GET", read + bad.replace("/", "%2F"), status=404)
    call("GET", read + "app.log&tail=0", status=422)
    assert get(read + "app.log&errors_only=true&tail=1")["lines"] == ["critical [REDACTED_CARD]"]
    assert get(read + "app.log&q=fixtureSecret")["lines"] == []
    masked = get(read + "app.log")["lines"]
    assert masked == [
        "first",
        "ERROR api_key=[REDACTED]",
        "critical [REDACTED_CARD]",
        '{"token":"[REDACTED]"}',
        "Authorization: Bearer [REDACTED]",
    ], masked
    exported = c.get("/api/admin/" + logs + "/download?filename=app.log")
    assert exported.status_code == 200 and exported.text == "\n".join(masked)
    assert "masked-app.log" in exported.headers["content-disposition"]
    passed.add(("GET", logs + "/download"))
    call("POST", dispute, dict(status="bad"), 422)
    call("POST", "foxima/disputes/99999/resolve", {}, 404)
    assert call("POST", dispute, dict(reply="  پاسخ  ")) == dict(id=1, status="resolved")
    assert get("foxima/disputes?status=resolved")["items"][0]["staff_reply"] == "پاسخ"
    assert call("POST", dispute, dict(status="open"))["status"] == "open"
    call("POST", bulk, dict(delta=1, round_step=0), 422)
    assert call("POST", bulk, dict(delta=10, panel_id=2))["count"] == 0
    assert call("POST", bulk, dict(delta=10, category_id=999999))["count"] == 0
    for mode, delta in [("percent", 12.5), ("fixed", 500), ("percent", -150)]:
        preview = call("POST", bulk, dict(mode=mode, delta=delta, panel_id=1))
        assert preview["dry_run"] and preview["count"] > 0
        for item in preview["items"]:
            assert item["new_price"] == preview_bulk_price(item["old_price"], mode=mode, delta=delta)
    change = dict(mode="fixed", round_step=1, dry_run=False, panel_id=1)
    applied = call("POST", bulk, dict(change, delta=3))
    restored = call("POST", bulk, dict(change, delta=-3))
    assert not applied["dry_run"] and applied["count"] == restored["count"] > 0
    for a, b in zip(applied["items"], restored["items"], strict=True):
        assert a["old_price"] + 3 == b["old_price"] and a["old_price"] == b["new_price"]

    def import_config(data, query="", status=200):
        response = c.post(
            "/api/admin/bundle" + query,
            files={"file": ("setup.json", json.dumps(data).encode(), "application/json")},
            timeout=30,
        )
        assert response.status_code == status, (response.status_code, response.text[:220])
        return response.json()

    template = {"format": "paurubot-bundle", "version": 1}
    import_config({}, status=422)
    import_config(dict(template, version=2), status=422)
    sample = dict(
        template,
        locations=[{"title": "Imported Location"}],
        categories=[{"title": "Child Category", "parent": "Top Category"}, {"title": "Top Category"}],
        plans=[
            {
                "title": "Imported Plan",
                "location": "Imported Location",
                "category": "Child Category",
                "price": 1500,
            }
        ],
        discount_codes=[
            {"code": "TARGETED", "plans": ["Imported Plan"], "value": 10},
            {"code": "NO-TARGET", "plans": ["Absent"]},
        ],
        forced_channels=[{"chat_id": "@fixture", "url": "https://t.me/fixture"}],
        log_channels=[{"topic": "sample", "chat_id": -1100}],
        trust_channels=[{"chat_id": -10001, "kinds": ["purchase", "other"]}],
        support_contacts=[
            {"title": "Fixture", "url": "tg://resolve?domain=fixture"},
            {"title": "Bad", "url": "http://bad.invalid"},
        ],
        settings={"rialit_api_key": "ignored", "unknown": "ignored"},
        setting_refs={"custom_location_id": "Imported Location"},
    )
    planned = import_config(sample)
    assert planned["dry_run"] and planned["created"]["categories"] == 2
    assert planned["created"]["discount_codes"] == 1 and len(planned["warnings"]) == 4, planned
    import_config(dict(sample, settings={"ticket_body_max": -2}), "?dry_run=false", 422)
    applied = import_config(sample, "?dry_run=false")
    assert applied == dict(planned, dry_run=False), applied
    replay = import_config(sample, "?dry_run=false")
    assert not replay["created"] and replay["updated"] == {"settings": 1}, replay
    sample["plans"][0]["price"] = 1800
    assert import_config(sample)["updated"]["plans"] == 1
    passed.add(("POST", "bundle"))
    reports["manual"] = get("manual-sales")
    download = c.get("/api/admin/bundle")
    assert download.status_code == 200, download.text[:140]
    assert "paurubot-bundle-" in download.headers["content-disposition"]
    assert download.headers["cache-control"] == "no-store"
    reports["bundle"] = download.json()
    assert "rialit_api_key" not in reports["bundle"]["settings"]
    assert "secret_fixture" not in download.text and "password_enc" not in download.text
    passed.add(("GET", "bundle"))
    assert expected <= passed, expected - passed
    print(f"{len(expected)} native admin operations exercised successfully")
    return (
        board,
        get(partner),
        get("partner-bots"),
        get("lotteries"),
        get(f"lotteries/{lid}/standings"),
        lid,
        reports,
    )


def mock_telegram(received=None):
    import threading
    from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
    from itertools import count

    threads = count(10)

    class Telegram(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            if data.get("text") == "&lt;preview&gt;":
                assert data["chat_id"] == 10001
                rows = data["reply_markup"]["inline_keyboard"]
                assert rows[0][0]["callback_data"] == "n:home:0"
                assert rows[1][0]["callback_data"] == "mn:buy"
                assert rows[2][0]["url"] == "https://example.org"
            if received is not None:
                received.append(data)
            chat = data.get("chat_id")
            result = {
                "/getChat": dict(
                    id=-10012346 if chat == "@denied" else -10012345,
                    username="fixture",
                    title="Fixture",
                    is_forum=True,
                ),
                "/getMe": dict(id=1),
                "/getChatMember": dict(status="administrator" if chat == -10012345 else "member"),
                "/createForumTopic": dict(message_thread_id=next(threads)),
                "/sendMessage": dict(message_id=555),
                "/sendPhoto": dict(message_id=556),
                "/deleteMessage": True,
                "/setMessageReaction": True,
                "/editMessageText": True,
                "/editMessageReplyMarkup": True,
                "/answerCallbackQuery": True,
            }[self.path]
            body = json.dumps(dict(ok="offline" not in data.get("text", ""), result=result)).encode()
            self.send_response(200)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    server = ThreadingHTTPServer(("127.0.0.1", 0), Telegram)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def probe(env, cache, key, token, initial, replacement):
    import io
    import tarfile
    import tempfile

    from paurubot.ops.backup import pg_env
    from paurubot.ops.crypto import encrypt_stream

    archives = tempfile.TemporaryDirectory()
    root = Path(archives.name)
    files = [f"paurubot-20261010-11111{i}.pbak" for i in range(4)]
    for name in files[:3]:
        (root / name).write_bytes(b"fixture" * 65536)
    schema = env["DATABASE_URL"].split("search_path%3D")[-1]
    assert re.fullmatch("native_[0-9a-f]{32}", schema)
    dump = subprocess.check_output(
        ["pg_dump", "--format=custom", "--schema-only", f"--schema={schema}"], env=pg_env(env["DATABASE_URL"])
    )
    manifest = {"format": 1, "files": {"db.dump": {"size": len(dump), "sha256": sha256(dump).hexdigest()}}}
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w") as archive:
        for filename, content in [
            ("db.dump", dump),
            ("manifest.json", json.dumps(manifest).encode()),
            ("keys.json", b'{"master_key":"sample"}'),
        ]:
            info = tarfile.TarInfo(filename)
            info.size = len(content)
            archive.addfile(info, io.BytesIO(content))
    raw.seek(0)
    with (root / files[0]).open("wb") as target:
        encrypt_stream(raw, target, "fixture-only", n_log2=10)
    (root / files[1]).write_bytes((root / files[0]).read_bytes()[:-1])
    (root / "app.log").write_text(
        "first\nERROR api_key=fixtureSecret\ncritical 1234-5678-9012-3456\n"
        + '{"token":"privateFixture"}'
        + "\nAuthorization: Bearer abc.xyz\n",
        encoding="utf-8",
    )
    (root / "linked.log").symlink_to(root / files[0])
    (root / files[3]).symlink_to(root / files[0])
    tg = mock_telegram()
    env = dict(
        env,
        BOT_MODE="polling",
        BOT_TOKEN="0:local-fixture",
        PAURU_TEST_TELEGRAM_PORT=str(tg.server_port),
        BACKUP_DIR=str(root),
        PAURUBOT_LOG_DIR=str(root),
        BACKUP_PASSPHRASE="fixture-only",
        PAURUBOT_PREVIOUS_BACKUP=str(root / files[0]),
        PAURUBOT_PRE_DEV_BACKUP=files[1],
    )
    proc = subprocess.Popen([sys.argv[1]], env=env, stderr=subprocess.PIPE, text=True)
    try:
        line = proc.stderr.readline()
        assert "listening on 127.0.0.1:" in line, line
        with httpx.Client(
            base_url="http://" + line.split()[-1], cookies={"pb_session": token}, trust_env=False
        ) as c:

            def login(staff, acting=None):
                cache.set(
                    key,
                    json.dumps(
                        dict(
                            staff_id=staff,
                            acting_shop_id=acting,
                            shop_id=1,
                            session_version=1,
                            ip="127.0.0.1",
                            csrf="test",
                            created_at=1,
                        )
                    ),
                    ex=120,
                )

            login(3)
            assert c.get("/api/admin/tools/service-gift").status_code == 403
            assert c.get("/api/admin/referrals/leaderboard").status_code == 403
            scoped = c.get("/api/admin/reports/sales").json()
            assert "providers" not in scoped and scoped["totals"] == dict(orders=1, amount=500), scoped
            export = c.get("/api/admin/reports/sales.csv")
            assert export.status_code == 200 and "provider" not in export.text and "9000" not in export.text
            assert c.get("/api/admin/reports/funnel").json()["steps"][0]["count"] == 2
            assert [v["customer_id"] for v in c.get("/api/admin/reports/top-customers").json()["items"]] == [
                4
            ]
            login(2)
            assert c.get("/api/admin/customers/1").json()["indicators"] is None
            assert c.get("/api/admin/reports/sales").status_code == 403
            for path in ("plans", "account-plans"):
                assert (
                    c.post("/api/admin/" + path, headers={"x-csrf-token": "test"}, json={}).status_code == 403
                )
            assert c.get("/api/admin/lotteries").status_code == 403
            for path in ("discounts/bulk", "gift-codes/bulk"):
                denied = c.post(
                    "/api/admin/" + path,
                    headers={"x-csrf-token": "test"},
                    json={"count": 2, "amount": 1, "value": 10},
                )
                assert denied.status_code == 403
            assert c.get("/api/admin/discounts").status_code == 403
            assert c.get("/api/admin/foxima/settings").status_code == 403
            assert (
                c.patch(
                    "/api/admin/foxima/settings", headers={"x-csrf-token": "test"}, json={"values": {}}
                ).status_code
                == 403
            )
            assert c.get("/api/admin/partner-bots").status_code == 403
            login(1, 2)
            assert c.get("/api/admin/settings").status_code == 403
            login(1, 3)
            assert c.get("/api/admin/partner-bots").status_code == 403
            groups = c.get("/api/admin/settings").json()["groups"]
            child = {v["key"]: v["value"] for group in groups.values() for v in group}
            assert child["languages"] == ["en"] and not child["trial_enabled"]
            assert child["rialit_api_key"] == {"set": False}
            login(1)
            from concurrent.futures import ThreadPoolExecutor

            path = "/api/auth/api-keys"
            headers = {"x-csrf-token": "test"}
            assert c.get(path).json() == {"items": []}
            assert c.post(path, json={"name": "test"}).status_code == 403
            for expiry in ("2001-01-01T00:00:00Z", "2099-01-01T00:00:00", "invalid"):
                assert (
                    c.post(path, headers=headers, json={"name": "test", "expires_at": expiry}).status_code
                    == 422
                )
            made = c.post(
                path, headers=headers, json={"name": " demo ", "expires_at": "2099-01-01T00:00:00Z"}
            )
            assert made.is_success, made.status_code
            assert made.headers["cache-control"] == "no-store"
            item = made.json()["item"]
            assert item["name"] == "demo" and item["read_only"]
            secret = made.json()["key"]
            assert secret.startswith("pbk_" + item["prefix"] + "_")
            assert c.get(path).json() == {"items": [item]}
            assert secret not in c.get(path).text and "key_hash" not in c.get(path).text
            bearer = {"Authorization": "Bearer " + secret}
            profile = c.get("/api/auth/me", headers=bearer)
            assert profile.is_success, profile.status_code
            assert profile.json()["csrf_token"] == ""
            assert not {"staff.manage", "panels.secrets", "backups.manage"} & set(
                profile.json()["permissions"]
            )
            assert c.get("/api/admin/dashboard", headers=bearer).is_success
            assert c.get(path, headers=bearer).json()["error"] == "needs_browser_session"
            assert c.get("/api/auth/sessions", headers=bearer).status_code == 403
            assert c.get(path).json()["items"][0]["last_used_at"]
            assert c.post("/api/admin/inbox/reset", headers=bearer).json()["error"] == "read_only_key"
            route = path + "/" + str(item["id"])
            login(2)
            assert c.get(path).json() == {"items": []}
            assert c.delete(route, headers=headers).status_code == 404
            login(1)
            assert c.delete(route).status_code == 403
            revoked = c.delete(route, headers=headers).json()["item"]
            assert revoked["revoked_at"] and c.delete(route, headers=headers).json()["item"] == revoked

            assert c.get("/api/auth/me", headers=bearer).json()["error"] == "invalid_api_key"

            def issue(n):
                return c.post(path, headers=headers, json={"name": str(n)}).status_code

            with ThreadPoolExecutor(max_workers=3) as pool:
                results = list(pool.map(issue, range(12)))
            assert sorted(results) == [200] * 10 + [409] * 2, results
            for row in c.get(path).json()["items"]:
                if not row["revoked_at"]:
                    assert c.delete(path + "/" + str(row["id"]), headers=headers).is_success
            from paurubot.auth.staff import _key_hash

            results = exercise(c, login, cache)
            login(1)
            change = "/api/auth/password"
            payload = {"current_password": initial, "new_password": replacement}
            writable = c.post(path, headers=headers, json={"name": "before change", "read_only": False})
            key_headers = {"authorization": "Bearer " + writable.json()["key"]}
            assert c.post("/api/admin/inbox/reset", headers=key_headers).json() == {"restored": 0}
            assert (
                c.delete(path + "/" + str(writable.json()["item"]["id"]), headers=key_headers).status_code
                == 403
            )
            assert c.post(change, headers={"x-csrf-token": "bad"}, json=payload).status_code == 403
            assert (
                c.post(
                    change, headers=headers, timeout=90, json=dict(payload, current_password="wrong")
                ).status_code
                == 400
            )
            assert not c.get(path).json()["items"][0]["revoked_at"]
            other = "session:" + sha256(uuid4().bytes).hexdigest()
            index = "staff_sessions:1"
            assert not cache.exists(index)
            cache.set(other, cache.get(key), ex=120)
            cache.sadd(index, other, key)
            cache.expire(index, 120)
            try:
                changed = c.post(change, headers=headers, timeout=90, json=payload)
                assert changed.is_success, changed.status_code
                assert changed.json()["ok"] and changed.json()["csrf_token"] != "test"
                assert not cache.exists(key, other)
                assert c.get("/api/auth/me", headers=key_headers).status_code == 401
                assert c.get("/api/auth/me", headers={"cookie": "pb_session=" + token}).status_code == 401
                rotated = changed.cookies["pb_session"]
                new_headers = {"cookie": "pb_session=" + rotated}
                assert (
                    c.get("/api/auth/me", headers=new_headers).json()["csrf_token"]
                    == changed.json()["csrf_token"]
                )
                assert all(row["revoked_at"] for row in c.get(path, headers=new_headers).json()["items"])
                assert c.post(
                    "/api/auth/logout", headers={**new_headers, "x-csrf-token": changed.json()["csrf_token"]}
                ).is_success
            finally:
                cache.delete(other)
                cache.srem(index, key, other)
            return results, item["prefix"], _key_hash(secret.split("_", 2)[2])
    finally:
        proc.terminate()
        proc.wait(timeout=10)
        tg.shutdown()
        tg.server_close()
        archives.cleanup()


async def telegram_tick(conn, env):
    from paurubot.security import secretbox

    received = []
    tg = mock_telegram(received)
    token = "0:local-fixture"
    env = dict(
        env,
        BOT_MODE="webhook",
        BOT_TOKEN=token,
        PAURU_RUST_TELEGRAM="1",
        PAURU_TEST_TELEGRAM_PORT=str(tg.server_port),
        PATH="/nonexistent",
    )
    await conn.execute(
        text("update shops set status='active',bot_token_enc=:token where id=4"),
        {"token": secretbox.encrypt("bot-token", token)},
    )
    for k, v in (
        ("help_items", [{"title": "Topic &", "text": "Body <test>"}]),
        ("record_delete_button", True),
        ("bot_enabled", True),
        ("admission_enabled", False),
        ("languages", ["fa", "en"]),
        ("menu_mode", "reply"),
        ("start_decorations", True),
        ("start_reaction", "🔥"),
        ("start_effect", "👍"),
        ("start_media", {"type": "custom_emoji", "text": "🔥", "id": "12345"}),
        ("start_media_enabled", True),
    ):
        await conn.execute(
            text(
                "insert into shop_settings(shop_id,key,value) values (1,:key,cast(:v as json)) on conflict(shop_id,key) do update set value=excluded.value"
            ),
            {"key": k, "v": json.dumps(v)},
        )
    await conn.commit()
    proc = await asyncio.create_subprocess_exec(sys.argv[1], env=env, stderr=asyncio.subprocess.PIPE)
    try:
        line = (await proc.stderr.readline()).decode()
        assert "listening on 127.0.0.1:" in line, line
        path = "/api/telegram/webhook"
        headers = {"x-telegram-bot-api-secret-token": sha256(("webhook:" + token).encode()).hexdigest()[:48]}
        user = {"id": 101, "first_name": "Sample", "is_bot": False}
        chat = {"type": "private", "id": 101}
        update = {
            "update_id": 100,
            "message": {"message_id": 50, "chat": chat, "from": user, "text": "/help"},
        }
        async with httpx.AsyncClient(base_url="http://" + line.split()[-1], trust_env=False) as c:
            assert (await c.post(path, json=update)).status_code == 403
            assert (await c.post(path + "/1", json=update, headers=headers)).status_code == 404
            assert (await c.post(path + "/4", json=update)).status_code == 403
            assert (await c.post(path, json=[], headers=headers)).status_code == 400
            assert (await c.post(path, content=b"0" * 1048577, headers=headers)).status_code == 413
            for suffix in ("", "", "/4"):
                res = await c.post(path + suffix, json=update, headers=headers)
                assert res.json() == {"ok": True}, res.text
            for i, data in enumerate(("n:help:0", "n:dismiss_notice:0"), 101):
                callback = {
                    "id": str(i),
                    "data": data,
                    "from": user,
                    "message": {"chat": chat, "from": {"id": 0}, "message_id": 55},
                }
                assert (
                    await c.post(path, json={"update_id": i, "callback_query": callback}, headers=headers)
                ).json() == {"ok": True}
            for i, cmd in enumerate(("/start", "/language"), 103):
                update["message"]["text"] = cmd
                update["update_id"] = i
                assert (await c.post(path, json=update, headers=headers)).json() == {"ok": True}
            callback["id"] = "105"
            callback["data"] = "l:en"
            assert (
                await c.post(path, json={"update_id": 105, "callback_query": callback}, headers=headers)
            ).json() == {"ok": True}
            pending = await conn.scalar(
                text("select id from verified_cards where photo_file_id='test-card' and shop_id=1")
            )
            assert pending
            reviewer = await conn.scalar(
                text("select telegram_id from staff where shop_id=1 and id=1 and role='owner' and is_active")
            )
            assert reviewer and reviewer != 101
            for i, (actor, action) in enumerate(((101, "no"), (reviewer, "ok"), (reviewer, "no")), 106):
                callback["id"] = str(i)
                callback["from"] = dict(user, id=actor)
                callback["message"]["chat"] = dict(chat, id=actor)
                callback["data"] = f"a:cardv:{action}:{pending}:0"
                response = await c.post(
                    path, json={"update_id": i, "callback_query": callback}, headers=headers
                )
                assert response.json() == {"ok": True}, response.text
        for _ in range(10):
            task = await asyncio.create_subprocess_exec(
                sys.argv[1], "telegram-once", env=env, stderr=asyncio.subprocess.PIPE
            )
            _, err = await asyncio.wait_for(task.communicate(), 25)
            assert task.returncode == 0, err
        rows = (
            await conn.execute(text("select status,payload from jobs where queue='telegram' order by id"))
        ).all()
        assert len(rows) == 10 and all(
            status == "done" and "Sample" not in str(payload) for status, payload in rows
        ), [r.status for r in rows]
        assert received[0]["reply_markup"]["inline_keyboard"][0][0]["callback_data"] == "n:help:0", received
        assert any(v.get("text") == "<b>Topic &amp;</b>\n\nBody &lt;test&gt;" for v in received), received
        assert {"chat_id": 101, "message_id": 55} in received, received
        assert any(v.get("reaction") == [{"type": "emoji", "emoji": "🔥"}] for v in received), received
        assert any(v.get("entities") and v["entities"][0]["length"] == 2 for v in received), received
        assert any(v.get("message_effect_id") == "5107584321108051014" for v in received), received
        assert (
            await conn.scalar(text("select locale from customers where shop_id=1 and telegram_id=101"))
            == "en"
        )
        assert any(v.get("reply_markup", {}).get("keyboard") and "Sample" in v["text"] for v in received), (
            received
        )
        assert (
            await conn.scalar(text("select status from verified_cards where id=:id"), {"id": pending})
            == "approved"
        )
        assert (
            await conn.scalar(
                text("select count(*) from jobs where dedupe_key=:key"), {"key": f"card:{pending}:result"}
            )
            == 1
        )
        assert (
            await conn.scalar(
                text("select count(*) from audit_log where action='card.approve' and shop_id=1")
            )
            == 1
        )
        answers = {v["callback_query_id"]: v for v in received if "callback_query_id" in v}
        assert (
            answers["106"]["show_alert"] and not answers["107"]["show_alert"] and answers["108"]["show_alert"]
        )
    finally:
        proc.terminate()
        await proc.wait()
        tg.shutdown()
        tg.server_close()
    print("Telegram root and reseller webhooks, duplicate updates and native help callbacks passed")


async def notify_tick(conn, env):
    # No external bot credentials or Python interpreter on the worker's PATH.
    await conn.execute(text("update service_claims set status='approved' where id=1 and shop_id=1"))
    await conn.execute(
        text(
            "update cancellation_requests set status='rejected',staff_note='example' where id=1 and shop_id=1"
        )
    )
    await conn.execute(
        text(
            """insert into shop_settings(shop_id,key,value) values (1,'loyalty_tiers','[{"min_spent": 0,"title":"Starter","percent": 5}]') on conflict(shop_id,key) do update set value=excluded.value"""
        )
    )
    review_id = await conn.scalar(
        m.VerifiedCard.__table__.insert()
        .values(
            shop_id=1,
            customer_id=1,
            masked="****1234",
            last4="1234",
            digest="synthetic",
            photo_file_id="test-card",
            status="pending",
        )
        .returning(m.VerifiedCard.id)
    )
    jobs = [
        ("unsupported", {}),
        ("card_verify", {"card_id": review_id}),
        ("payment_voided", {"payment_id": 9501}),
        ("wallet_adjusted", {"delta": -200}),
        ("transfer_received", {"amount": 400, "name": "<test>"}),
        ("private_code", {"code": "X"}),
        ("ticket_closed", {"ticket_id": 1, "subject": "example"}),
        ("card_verify_result", {"approved": True}),
        ("reseller_decision", {"approved": True, "web_username": "user"}),
        ("referral_joined", {"name": "test"}),
        ("referral_config_ready", {}),
        ("tier_up", {}),
        ("service_claim_decided", {"claim_id": 1, "customer_id": 99999}),
        ("cancellation_decided", {"request_id": 1, "customer_id": 99999}),
        ("payment_fix_requested", {"payment_id": 9603, "kind": "card"}),
        ("panel_alert", {"panel_id": 1, "event": "node_up", "node": "edge"}),
        ("domain_alert", {"event": "cert_expiring", "host": "test.invalid", "days": 7}),
        ("report", {"topic": "trials", "key": "btn_buy"}),
        ("reserve_notice", {"order_id": 999999, "time": "2025-01-01T00:00:00+00:00"}),
        (
            "staff_message",
            {"customer_ids": [1] + list(range(50001, 50020)) + [1], "text": "Hello", "reply": True},
        ),
        ("wallet_adjusted", {}),
    ]
    await conn.execute(
        text(
            "insert into log_channels(shop_id,topic,chat_id,thread_id,created_at) values(1,'orders',-100501,71,now()) on conflict(shop_id,topic) do update set chat_id=-100501,thread_id=71"
        )
    )
    first = await conn.scalar(text("select max(id) from jobs"))
    for kind, payload in jobs:
        await conn.execute(
            m.Job.__table__.insert(),
            dict(
                shop_id=1,
                queue="notify",
                kind=kind,
                payload={"customer_id": 1, **payload},
                run_at=datetime(2001, 1, 1, tzinfo=UTC),
            ),
        )
    await conn.commit()
    received = []
    tg = mock_telegram(received)
    try:
        for tick in range(len(jobs)):
            if tick == len(jobs) - 1:
                done = await conn.scalar(
                    text(
                        """update jobs set run_at='2000-01-01' where id>:first and status='queued' and attempts=0 and kind='staff_message' returning payload->>'done'"""
                    ),
                    {"first": first},
                )
                assert done == "20"
                await conn.commit()
            proc = await asyncio.create_subprocess_exec(
                sys.argv[1],
                "notify-once",
                env={
                    **env,
                    "BOT_TOKEN": "0:local-fixture",
                    "OWNER_TELEGRAM_IDS": "886677",
                    "PAURU_TEST_TELEGRAM_PORT": str(tg.server_port),
                    "PATH": "/nonexistent",
                },
                stderr=asyncio.subprocess.PIPE,
            )
            _, err = await asyncio.wait_for(proc.communicate(), 30)
            assert proc.returncode == 0, err
    finally:
        tg.shutdown()
        tg.server_close()
    photos = [v for v in received if v.get("photo") == "test-card"]
    assert any(
        v["chat_id"] == 886677
        and "****1234" in v["caption"]
        and f"a:cardv:ok:{review_id}:0" in str(v["reply_markup"])
        for v in photos
    ), photos
    assert all(v["chat_id"] != 89123 for v in photos)
    assert len([v for v in received if v.get("text") == "Hello"]) == 2
    assert any(v.get("chat_id") == -100501 and v.get("message_thread_id") == 71 for v in received)
    assert any("rc:resend:9603" in str(v.get("reply_markup")) for v in received)
    rows = (
        await conn.execute(
            text("select status,attempts from jobs where id>:first order by id"), {"first": first}
        )
    ).all()
    assert rows == [("queued", 0)] + [("done", 1)] * 19 + [("dead", 1)], rows
    assert (
        await conn.scalar(
            text("select payload->>'done' from jobs where id>:first and kind='staff_message'"),
            {"first": first},
        )
        == "21"
    )
    print(
        "Rust notification worker handled nineteen kinds, isolated unknown jobs and rejected malformed data"
    )


async def maintenance_tick(conn, env, cache):
    tasks = ["jobs.cleanup", "audit.cleanup", "tickets.auto_close", "ticket_media.cleanup"]
    tasks.extend(
        ["usage_history.cleanup", "guests.cleanup", "foxima_temp_texts_sweep", "foxima_telemetry_prune"]
    )
    tasks.append("ledger.reconcile")
    keys = [prefix + task for task in tasks for prefix in ("cron:state:", "cron:run_now:", "lock:periodic:")]
    other = "cron:run_now:payments.sweep"
    assert not cache.exists(*keys, other)
    await conn.execute(
        text("INSERT INTO shop_settings(shop_id,key,value) VALUES (1,'cron_overrides',CAST(:cfg AS json))"),
        {"cfg": json.dumps({tasks[0]: {"enabled": False}, tasks[1]: {"enabled": False}})},
    )
    await conn.commit()

    async def tick():
        cmd = await asyncio.create_subprocess_exec(
            sys.argv[1],
            "maintenance-once",
            env=env,
            stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.PIPE,
        )
        out, err = await asyncio.wait_for(cmd.communicate(), 30)
        assert cmd.returncode == 0, err
        rows = [json.loads(line) for line in out.splitlines()]
        ledger = next(r for r in rows if r["task"] == "ledger.reconcile")
        assert ledger["affected"] == 0 and ledger["discrepancies"] == 0
        return {r["task"] for r in rows}

    try:
        for key in [
            "cron:run_now:" + tasks[1],
            "lock:periodic:" + tasks[2],
            "cron:run_now:" + tasks[2],
            other,
        ]:
            assert cache.set(key, "1", nx=True, ex=120)
        assert await tick() == {tasks[1], *tasks[3:]}
        assert cache.exists("cron:run_now:" + tasks[2], other) == 2
        assert not cache.exists("cron:run_now:" + tasks[1])
        cache.delete("lock:periodic:" + tasks[2])
        assert await tick() == {tasks[2], *tasks[3:]}
        assert cache.exists(other)
        assert not cache.exists("cron:state:" + tasks[0])
        for name, count in zip(tasks[1:], (1, 1, 2, 2, 2, 2, 2, 2), strict=True):
            key = "cron:state:" + name
            state = json.loads(cache.get(key))
            assert state["last_status"] == "ok" and state["run_count"] == count
            assert state["last_error"] is None and state["last_duration_ms"] >= 0
            assert datetime.fromisoformat(state["last_run_at"]).tzinfo
            assert 1209500 < cache.ttl(key) <= 1209600
            assert not cache.exists("lock:periodic:" + name, "cron:run_now:" + name)
    finally:
        cache.delete(*keys, other)


async def first_run(conn, env, cache):
    from paurubot.ledger.accounts import SYSTEM_ACCOUNTS
    from paurubot.security.tokens import verify_password

    unit = "first_" + uuid4().hex
    await conn.rollback()
    await conn.execute(text(f"CREATE SCHEMA {unit}"))
    await conn.execute(text(f"SET search_path TO {unit}"))
    await conn.run_sync(Base.metadata.create_all)
    await conn.commit()
    url = env["DATABASE_URL"].split("?")[0] + "?options=-csearch_path%3D" + unit
    key = "setup:token_sha256"
    digest = None
    proc = None

    async def issue():
        command = await asyncio.create_subprocess_exec(
            sys.argv[1],
            "setup-token",
            env={**env, "DATABASE_URL": url},
            stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.PIPE,
        )
        out, err = await asyncio.wait_for(command.communicate(), 15)
        return command.returncode, out.strip(), err

    try:
        assert not cache.exists("lock:setup", key)
        results = await asyncio.gather(issue(), issue())
        assert sorted(rc for rc, _, _ in results) == [0, 1]
        code = next(out for rc, out, _ in results if rc == 0).decode()
        digest = sha256(code.encode()).hexdigest()
        assert len(code) == 32 and cache.get(key) == digest.encode()
        assert 86000 < cache.ttl(key) <= 86400
        assert any(rc and not out and b"already exists" in err for rc, out, err in results)
        proc = await asyncio.create_subprocess_exec(
            sys.argv[1], env={**env, "DATABASE_URL": url}, stderr=asyncio.subprocess.PIPE
        )
        line = (await proc.stderr.readline()).decode()
        assert "listening on 127.0.0.1:" in line, line
        async with httpx.AsyncClient(base_url="http://" + line.split()[-1], trust_env=False, timeout=90) as c:
            path = "/api/setup/complete"
            payload = dict(
                token=code,
                username="First.Owner",
                password=uuid4().hex,
                shop_title="  فروشگاه  ",
                telegram_id=1234,
            )
            assert (await c.get("/api/setup/status")).json() == {"setup_required": True}
            assert (await c.post(path, json={**payload, "token": uuid4().hex})).status_code == 403
            results = await asyncio.gather(c.post(path, json=payload), c.post(path, json=payload))
            assert sorted(r.status_code for r in results) == [200, 409], [r.text for r in results]
            assert next(r.json() for r in results if r.is_success) == dict(shop_id=1, owner_id=1)
            assert not cache.exists(key)
            rc, out, err = await issue()
            assert rc and not out and b"already set up" in err and not cache.exists(key)
            assert (await c.post(path, json=payload)).status_code == 409
            assert (await c.get("/api/setup/status")).json() == {"setup_required": False}
        assert (await conn.execute(text("SELECT title FROM shops"))).scalar_one() == "فروشگاه"
        hashed = (
            await conn.execute(
                text("SELECT password_hash FROM staff WHERE role='owner' AND shop_id=1 AND telegram_id=1234")
            )
        ).scalar_one()
        assert verify_password(payload["password"], hashed)
        assert (
            dict((await conn.execute(text("SELECT code,kind FROM ledger_accounts"))).all()) == SYSTEM_ACCOUNTS
        )
        assert await conn.scalar(text("SELECT value FROM shop_settings WHERE key='start_reaction'")) == "🔥"
        assert await conn.scalar(text("SELECT count(*) FROM audit_log WHERE action='setup.completed'")) == 1
        await maintenance_tick(conn, {**env, "DATABASE_URL": url}, cache)
    finally:
        if proc and proc.returncode is None:
            proc.terminate()
            await proc.wait()
        if digest is not None:
            cache.eval(
                "if redis.call('get',KEYS[1])==ARGV[1] then return redis.call('del',KEYS[1]) end return 0",
                1,
                key,
                digest,
            )
        await conn.rollback()
        await conn.execute(text(f"DROP SCHEMA {unit} CASCADE"))
        await conn.commit()


async def recovery(conn, env, cache):
    from paurubot.auth import password_reset
    from paurubot.security.tokens import verify_password

    actor = uuid4().int % (10**12) + 100
    username = uuid4().hex
    async with AsyncSession(conn) as session:
        staff = await session.get(m.Staff, 1)
        staff.telegram_id = actor
        staff.username = username
        await session.flush()
        valid = password_reset._binding(staff)
        await session.commit()
    await conn.execute(
        text(
            "INSERT INTO staff_api_keys(staff_id,name,prefix,key_hash,read_only,created_at) VALUES (1,'test','fixture','unused',true,now())"
        )
    )
    await conn.commit()
    new = uuid4().hex
    code = uuid4().hex
    reset_key = password_reset._key(code)
    peer = sha256(b"127.0.0.1").hexdigest()
    verify = "rl:password-reset:v1:verify:" + peer
    sends = "rl:password-reset:v1:send:ip:" + peer
    assert not cache.exists(verify, sends)
    index = "staff_sessions:1"
    old = "session:" + sha256(uuid4().bytes).hexdigest()
    cache.set(
        old,
        json.dumps(dict(staff_id=1, shop_id=1, session_version=2, ip="127.0.0.1", csrf="test", created_at=1)),
        ex=120,
    )
    cache.sadd(index, old)
    cache.expire(index, 120)
    proc = await asyncio.create_subprocess_exec(
        sys.argv[1], env={**env, "BOT_TOKEN": ""}, stderr=asyncio.subprocess.PIPE
    )
    try:
        line = (await proc.stderr.readline()).decode()
        assert "listening on 127.0.0.1:" in line, line
        async with httpx.AsyncClient(base_url="http://" + line.split()[-1], trust_env=False, timeout=90) as c:
            path = "/api/auth/password-reset/"
            for name in (username, uuid4().hex):
                assert (await c.post(path + "request", json={"username": name})).json() == {"ok": True}
            payload = {"token": code, "new_password": new}
            cache.set(reset_key, valid, ex=120)
            assert (
                await c.post(path + "confirm", json=dict(payload, new_password="short"))
            ).status_code == 422
            assert cache.get(reset_key) == valid.encode()
            changed = json.loads(valid)
            changed["telegram_id"] += 1
            cache.set(reset_key, json.dumps(changed, sort_keys=True, separators=(",", ":")), ex=120)
            assert (await c.post(path + "confirm", json=payload)).status_code == 400
            cache.set(reset_key, valid, ex=120)
            responses = await asyncio.gather(*(c.post(path + "confirm", json=payload) for _ in range(2)))
            assert sorted(r.status_code for r in responses) == [200, 400], [r.status_code for r in responses]
            assert all("set-cookie" not in r.headers for r in responses)
            assert not cache.exists(reset_key, old)
            assert (await c.post(path + "confirm", json=payload)).status_code == 400
            cache.set(verify, 10, ex=60)
            assert (await c.post(path + "confirm", json=payload)).status_code == 429
            stored, version = (
                await conn.execute(text("SELECT password_hash,session_version FROM staff WHERE id=1"))
            ).one()
            assert version == 3 and verify_password(new, stored)
            assert (
                await conn.scalar(
                    text("SELECT count(*) FROM staff_api_keys WHERE staff_id=1 AND revoked_at IS NULL")
                )
                == 0
            )
            assert (
                await conn.scalar(text("SELECT count(*) FROM audit_log WHERE action='auth.password_reset'"))
                == 1
            )
            from paurubot.auth.staff import _code_hash

            request = "/api/auth/code"
            for name in (username, uuid4().hex):
                assert (await c.post(request, json={"username": name})).json() == {"ok": True}
            otp = "otp:code:1"
            attempts = "otp:tries:1"
            assert not cache.exists(otp, attempts)
            try:
                code = f"{uuid4().int % 1000000:06d}"
                cache.set(otp, _code_hash(1, code), ex=120)
                body = {"username": username.upper(), "code": code}
                url = request + "/verify"
                assert (await c.post(url, json=dict(body, code="123"))).status_code == 422
                assert cache.exists(otp)
                signed = await c.post(url, json=body)
                assert signed.is_success, signed.status_code
                assert signed.json()["id"] == 1 and not cache.exists(otp)
                assert (await c.get("/api/auth/me")).json() == signed.json()
                assert (await c.post(url, json=body)).status_code == 401
                assert (
                    await c.post("/api/auth/logout", headers={"x-csrf-token": signed.json()["csrf_token"]})
                ).is_success
                assert (
                    await conn.scalar(text("SELECT count(*) FROM audit_log WHERE action='auth.login_code'"))
                    == 1
                )
            finally:
                cache.delete(otp, attempts)
    finally:
        proc.terminate()
        await proc.wait()
        cache.delete(old, reset_key, sends, verify)
        cache.srem(index, old)


async def main():
    url = os.environ["DATABASE_URL"].replace("postgresql+asyncpg://", "postgresql://")
    redis = os.environ["REDIS_URL"]
    db = urlsplit(url)
    if (
        db.hostname not in ("127.0.0.1", "localhost")
        or db.query
        or not db.path.endswith("_test")
        or urlsplit(redis).hostname not in ("127.0.0.1", "localhost")
    ):
        raise ValueError("Local disposable services required")
    from paurubot.config import get_settings
    from paurubot.security import secretbox

    os.environ["MASTER_KEY"] = secretbox.generate_master_key()
    get_settings.cache_clear()
    schema = "native_" + uuid4().hex
    engine = create_async_engine(url.replace("postgresql://", "postgresql+asyncpg://"))
    cache = Redis.from_url(redis)
    token = uuid4().hex
    key = "session:" + sha256(token.encode()).hexdigest()
    async with engine.connect() as conn:
        await conn.execute(text(f"CREATE SCHEMA {schema}"))
        await conn.commit()
        try:
            await conn.execute(text(f"SET search_path TO {schema}"))
            await conn.run_sync(Base.metadata.create_all)
            await conn.commit()
            async with AsyncSession(conn) as session:
                from paurubot.security.tokens import hash_password, verify_password

                initial, replacement = uuid4().hex, uuid4().hex
                await seed(session, hash_password(initial))
            env = dict(
                os.environ,
                DATABASE_URL=url + "?options=-csearch_path%3D" + schema,
                ENVIRONMENT="test",
                PAURU_RUST_MANAGEMENT_WRITES="1",
                PAURU_RUST_LOGIN="1",
                PAURU_RUST_INBOX_WRITES="1",
                PAURU_RUST_PORT="0",
                PUBLIC_URL="http://127.0.0.1",
            )
            from rust_panel_fixture import local_panel

            with local_panel() as endpoint:
                await conn.execute(
                    m.Panel.__table__.update()
                    .where(m.Panel.id.in_([1, 3]))
                    .values(**endpoint, password_enc=secretbox.encrypt("panel", "local-only"))
                )
                await conn.commit()
                (
                    (board, detail, directory, lotteries, ranking, lid, reports),
                    prefix,
                    digest,
                ) = await asyncio.to_thread(probe, env, cache, key, token, initial, replacement)
            for name, expected in [
                ("rialit_api_key", "secret_fixture"),
                ("tetraminator_api_key", "local_fixture"),
            ]:
                encrypted = await conn.scalar(
                    text("SELECT value->>'enc' FROM shop_settings WHERE shop_id=1 AND key=:key"),
                    {"key": name},
                )
                assert secretbox.decrypt("payment", encrypted) == expected
            hashed, version = (
                await conn.execute(text("SELECT password_hash,session_version FROM staff WHERE id=1"))
            ).one()
            assert (
                version == 2 and verify_password(replacement, hashed) and not verify_password(initial, hashed)
            )
            assert await conn.scalar(
                text("SELECT key_hash=:digest FROM staff_api_keys WHERE prefix=:prefix"),
                {"digest": digest, "prefix": prefix},
            )
            assert (
                await conn.execute(
                    text(
                        "SELECT count(*) FROM staff_api_keys WHERE revoked_at IS NOT NULL AND length(key_hash)=64"
                    )
                )
            ).scalar_one() == 12
            assert (
                await conn.execute(text("SELECT count(*) FROM audit_log WHERE entity='staff_api_key'"))
            ).scalar_one() == 23
            from types import SimpleNamespace

            from paurubot.api.routes.admin import partner_bots
            from paurubot.core.partner_network import partner_network_leaderboard

            async with AsyncSession(conn) as session:
                staff = SimpleNamespace(shop_id=1, scoped=False, is_acting=False)
                from paurubot.api.routes.admin import growth, manual_sales, people, system, tools

                profile = await session.get(m.ResellerProfile, 1)
                assert reports["resellers"] == await people.resellers(staff, session)
                assert reports["staff_hub"] == await people._hub_view(session, profile, staff=True)
                assert reports["own_hub"] == await people._hub_view(session, profile, staff=False)
                reseller = SimpleNamespace(
                    shop_id=1, scoped=True, staff=SimpleNamespace(reseller_profile_id=1)
                )
                from paurubot.core import bundle

                reference = await bundle.export(session, 1)
                assert reports["bundle"].keys() == reference.keys()
                for section, expected_part in reference.items():
                    observed = reports["bundle"][section]
                    if isinstance(expected_part, list) and section != "plans":
                        expected_part = sorted(expected_part, key=lambda row: json.dumps(row, sort_keys=True))
                        observed = sorted(observed, key=lambda row: json.dumps(row, sort_keys=True))
                    assert observed == expected_part, (
                        section,
                        repr(observed)[:130],
                        repr(expected_part)[:130],
                    )
                assert reports["subs"] == await people.sub_resellers(reseller, session)
                assert reports["billing"] == await people._billing_view(session, profile)
                assert reports["billing_csv"] == (await people._billing_csv(session, profile)).body
                assert reports["sales"] == await system.sales_report(staff, session)
                assert reports["top-customers"] == await system.top_customers_report(staff, session, limit=20)
                assert reports["funnel"] == await system.funnel_report(staff, session)
                assert reports["referrals"] == await growth.referral_leaderboard(
                    staff, session, days=0, limit=50
                )
                assert reports["ranking"] == await tools.reseller_ranking(staff, session)
                assert reports["manual"] == await manual_sales.inventory(
                    staff, session, search="", remaining_days=None, limit=25, offset=0
                )
                from paurubot.core.manual_stock import decode

                values = await conn.scalars(
                    text("select payload_enc from stock_items where name is not null order by id")
                )
                text_part, file_part = [decode(secretbox.decrypt("stock", token))[0] for token in values]
                assert text_part.text == "سرویس" and file_part.content() == bytes([1, 2])
                print("Manual inventory and encrypted multipart imports match Python")
                assert reports["csv"] == (await system.sales_csv(staff, session)).body
                print("Sales, CSV, top customers, funnel and rankings match Python")
                owner = SimpleNamespace(shop_id=1, can=lambda permission: True)
                from paurubot.api.routes.admin import customers

                owner.scoped = False
                from paurubot.api.routes.admin import own_bots
                from paurubot.core import resale

                expected_bots = await own_bots.customer_bots(staff, session)
                assert reports["bots"] == expected_bots, (reports["bots"], expected_bots)
                for shop_id, field, endpoint in [
                    (3, "logs", "customer-bots/3/logs.csv"),
                    (4, "mine", "my-bot/logs.csv"),
                ]:
                    logs = await resale.bot_logs(
                        session, await session.get(m.Shop, shop_id), staff=shop_id == 3
                    )
                    assert reports[field] == logs, field
                    assert reports[endpoint] == resale.bot_logs_csv(logs)
                print("Staff and reseller activity feeds and CSV match Python")
                for cid, result in reports["customers"].items():
                    expected = await customers.customer_detail(cid, owner, session)
                    assert result == expected, (cid, [k for k in expected if result.get(k) != expected[k]])
                print("Customer files and wallet history match Python")
                assert lotteries == await growth.list_lotteries(owner, session)
                assert ranking == await growth.lottery_standings(lid, owner, session, offset=0, limit=50)
                print("Lottery list, awards and standings match Python")
                assert board == await partner_network_leaderboard(session, 1)
                assert detail == await partner_bots.get_partner(3, staff, session)
                assert directory == await partner_bots.list_partner_bots(staff, session)
            print("Partner directory, detail and leaderboard match Python")
            from paurubot.core.announcements import Publish, _fingerprint

            fingerprint = _fingerprint(
                Publish.model_validate(
                    dict(
                        title="اطلاعیه",
                        text="sample",
                        kind="operational",
                        request_key="a6dc9f7a-7b5f-45de-b1d3-68eeaf30fafc",
                        starts_at="2025-01-01T04:30:00.120+03:30",
                    )
                )
            )
            assert (
                await conn.scalar(text("select fingerprint from announcements where revoked_at is not null"))
                == fingerprint
            )
            assert (
                await conn.scalar(text("select count(*) from audit_log where action='announcement.revoke'"))
                == 1
            )
            assert (
                await conn.scalar(text("select count(*) from ledger_journals where kind='commission'")) == 1
            )
            assert (
                await conn.scalar(
                    text("select balance from ledger_accounts where shop_id=1 and code='wallet:1'")
                )
                == 407 + 150
            )
            assert await conn.scalar(text("select count(*) from ledger_journals where kind='reward'")) == 1
            assert await conn.scalar(text("select count(*) from jobs where kind='lottery_result'")) == 2
            assert await conn.scalar(text("select sum(amount) from ledger_entries")) == 0
            assert (
                await conn.scalar(
                    text(
                        "SELECT count(*) FROM jobs WHERE queue='ops' AND kind='backup' AND max_attempts=2 AND payload->>'label'='staff:1' AND shop_id=1"
                    )
                )
                == 1
            )
            lines = (
                await conn.execute(
                    text(
                        "SELECT a.code,e.amount FROM settlements s JOIN ledger_entries e ON e.journal_id=s.journal_id JOIN ledger_accounts a ON a.id=e.account_id WHERE s.reference='smoke-bank' ORDER BY a.code"
                    )
                )
            ).all()
            assert lines == [("bank", -123), ("gateway:card", 123)]
            assert await conn.scalar(text("select count(*) from jobs where kind='wallet_adjusted'")) == 2
            assert (
                await conn.scalar(
                    text(
                        "select count(*) from ledger_journals where kind='refund' and idempotency_key='order:2:refund'"
                    )
                )
                == 1
            )
            assert (
                await conn.scalar(
                    text("select delta from club_entries where customer_id=1 and event='refund:2'")
                )
                == -12
            )
            assert await conn.scalar(text("select count(*) from jobs where dedupe_key like 'ban:1:%'")) == 1
            assert (
                await conn.scalar(text("select count(*) from ledger_journals where kind='adjustment'")) == 2
            )
            assert (
                await conn.scalar(text("select count(*) from jobs where dedupe_key='order:999:provision'"))
                == 1
            )
            assert (
                await conn.scalar(
                    text(
                        "select count(*) from audit_log where action in ('discount.bulk_create','gift.bulk_create') and shop_id=1"
                    )
                )
                == 2
            )
            assert (
                await conn.scalar(
                    text(
                        "select count(*) from plans where shop_id=1 and is_active and title<>'Imported Plan'"
                    )
                )
                == 1
            )
            assert list(
                await conn.scalars(
                    text("select price from plans where shop_id=1 and is_active and title='Imported Plan'")
                )
            ) == [1500]
            assert (
                await conn.scalar(
                    text("select count(*) from audit_log where action='bundle.import' and shop_id=1")
                )
                == 2
            )
            assert await conn.scalar(text("select count(*) from discount_codes where code='NO-TARGET'")) == 0
            assert await conn.scalar(text("select options->'allowed_group_ids' from panels where id=2")) == [
                "a"
            ]
            assert (
                await conn.scalar(
                    text("select count(*) from ticket_messages where is_internal and text='internal'")
                )
                == 1
            )
            assert await conn.scalar(text("select count(*) from audit_log where action='ticket.reopen'")) == 1
            assert (
                await conn.scalar(
                    text(
                        "select count(*) from audit_log where action in ('ticket.close','ticket.reject','ticket.duplicate')"
                    )
                )
                == 3
            )
            assert await conn.scalar(text("select count(*) from jobs where kind='ticket_closed'")) == 3
            assert (
                await conn.scalar(
                    text(
                        "select count(*) from ticket_messages where author_type='customer' and author_id=3 and text='follow up'"
                    )
                )
                == 1
            )
            assert (
                await conn.scalar(
                    text(
                        "select count(*) from ticket_messages where author_type='staff' and text='hello world'"
                    )
                )
                == 1
            )
            assert await conn.scalar(text("select count(*) from jobs where kind='private_code'")) == 1
            ciphertext = await conn.scalar(text("select payload_enc from stock_items where note='test'"))
            assert "کارت تست" not in ciphertext and secretbox.decrypt("stock", ciphertext) == "کارت تست"
            assert await conn.scalar(text("select count(*) from audit_log where action='stock.view'")) == 3
            assert (
                await conn.scalar(
                    text(
                        "select count(*) from audit_log where action like 'stock.%' and after::text like '%کارت تست%'"
                    )
                )
                == 0
            )
            assert await conn.scalar(text("select price from plans where id=1")) == 11000
            assert (
                await conn.scalar(
                    text("select count(*) from jobs where kind='gift' and payload->>'audience'='buyers'")
                )
                == 1
            )
            assert (
                await conn.scalar(
                    text(
                        "select count(*) from jobs where kind='service' and payload->'gift_target'->>'target'='2147483748'"
                    )
                )
                == 1
            )
            assert (
                await conn.scalar(
                    text(
                        "select count(*) from jobs j join broadcasts b on j.dedupe_key='broadcast:'||b.id where b.scheduled_at=j.run_at"
                    )
                )
                == 1
            )
            assert await conn.scalar(text("select count(*) from broadcasts where shop_id=2")) == 1
            assert (
                await conn.scalar(text("select count(*) from jobs where dedupe_key='broadcast:1:run:1'")) == 1
            )
            # Only these scoped actions belong to the reseller.
            delegated = (
                await conn.execute(
                    text(
                        "SELECT shop_id,actor_id,action FROM audit_log WHERE shop_id IS DISTINCT FROM 1 OR actor_id IS DISTINCT FROM 1 ORDER BY action"
                    )
                )
            ).all()
            assert (
                await conn.scalar(
                    text(
                        "SELECT count(*) FROM jobs WHERE kind='reseller_decision' AND payload->>'web_username'='r106'"
                    )
                )
                == 1
            )
            assert (
                await conn.scalar(
                    text(
                        "SELECT count(*) FROM staff WHERE role='reseller' AND telegram_id=106 AND username='r106' AND password_hash IS NULL"
                    )
                )
                == 1
            )
            assert (
                await conn.scalar(
                    text("SELECT session_version FROM staff WHERE shop_id=5 AND telegram_id=201")
                )
                == 3
            )
            assert list(
                await conn.scalars(
                    text(
                        "SELECT payload->>'alert' FROM jobs WHERE shop_id=5 AND queue='notify' AND kind='own_panel_alert' ORDER BY id"
                    )
                )
            ) == ["own_paused_hold", "own_resumed", "own_paused_expired"]
            assert delegated == [
                (1, 3, "reseller.debt_settled"),
                (1, 3, "reseller_bot.stopped"),
                (1, 3, "reseller_bot.webhook_repoint"),
                (1, 3, "subreseller.create"),
                (1, 3, "subreseller.update"),
            ], delegated
            assert await conn.scalar(text("select count(*) from audit_log where shop_id=1")) >= 30
            from base64 import b64decode
            from io import BytesIO

            from PIL import Image

            from paurubot.api.install_brand import SIZES

            icons = (
                await conn.scalar(
                    text("SELECT value FROM shop_settings WHERE shop_id=1 AND key='install_admin'")
                )
            )["icons"]
            assert set(icons) == set(SIZES)
            for filename, size in SIZES.items():
                with Image.open(BytesIO(b64decode(icons[filename]))) as icon:
                    assert icon.size == (size, size) and icon.format == "PNG"
                    assert icon.getpixel((size // 2, size // 2)) == (255, 0, 0, 255)
                    assert icon.getpixel((0, 0))[3] == (
                        255 if filename in ("apple-touch-icon.png", "icon-maskable-512.png") else 0
                    )
            assert (
                await conn.scalar(text("SELECT count(*) FROM audit_log WHERE action='payment.rejected'")) == 2
            )
            assert (
                await conn.scalar(
                    text(
                        "SELECT count(*) FROM jobs WHERE kind IN ('payment_rejected','review_decided') AND shop_id=1 AND payload->>'payment_id'='1'"
                    )
                )
                == 2
            )
            assert await conn.scalar(text("SELECT status FROM payments WHERE id=2")) == "paid"
            assert await conn.scalar(text("select status from payments where id=9502")) == "paid"
            assert await conn.scalar(text("select card_trust from customers where id=6")) == "blocked"
            assert await conn.scalar(text("select auto_renew from services where id=9501")) is None
            assert await conn.scalar(text("select status from orders where id=9501")) == "refunded"
            assert (
                await conn.scalar(
                    text("select balance from ledger_accounts where code='wallet:6' and shop_id=1")
                )
                == 0
            )
            assert (
                await conn.scalar(
                    text("select count(*) from ledger_journals where idempotency_key='payment:9502:void'")
                )
                == 0
            )
            assert (
                await conn.scalar(
                    text(
                        "select count(*) from jobs where kind in ('payment_voided','void_service') and payload->>'payment_id'='9501'"
                    )
                )
                == 2
            )
            assert list(
                await conn.scalars(
                    text("SELECT status FROM payments WHERE id BETWEEN 9601 AND 9604 ORDER BY id")
                )
            ) == ["paid", "paid", "pending", "disputed"]
            assert (
                await conn.scalar(
                    text(
                        "select count(*) from jobs where queue='payments' and kind='fulfill' and payload->>'payment_id' in ('9601','9602')"
                    )
                )
                == 2
            )
            assert (
                await conn.scalar(
                    text(
                        "select count(*) from jobs where shop_id=1 and queue='provision' and kind='refresh_service' and payload->>'service_id'='1' and status='queued'"
                    )
                )
                == 1
            )
            assert await conn.scalar(text("select status from services where id=1")) == "active"
            await notify_tick(conn, env)
            await recovery(conn, env, cache)
            await telegram_tick(conn, env)
            await first_run(conn, env, cache)
        finally:
            cache.delete(key)
            await conn.rollback()
            await conn.execute(text(f"DROP SCHEMA {schema} CASCADE"))
            await conn.commit()
    await engine.dispose()
    print("Rust management contracts passed")


if __name__ == "__main__":
    asyncio.run(main())
