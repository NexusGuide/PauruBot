"""Exercise a built pauru-server against a temporary schema in a local test database."""

import asyncio
import csv
import io
import json
import os
import subprocess
import sys
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.parse import urlsplit
from uuid import uuid4

import asyncpg
import httpx
from alembic.script import ScriptDirectory
from argon2 import PasswordHasher
from redis import Redis

from paurubot import __version__
from paurubot.db.migrate import alembic_config


def sessions(client: httpx.Client, url: str, staff: int, writes: bool) -> None:
    cache = Redis.from_url(url)
    index = f"staff_sessions:{staff}"
    tokens = [uuid4().hex for _ in range(11)]
    keys = ["session:" + sha256(t.encode()).hexdigest() for t in tokens]
    path = "/api/auth/sessions"

    def request(i: int):
        return client.get(path, headers={"cookie": "pb_session=" + tokens[i]})

    assert not cache.exists(index)
    try:
        for n, key in enumerate(keys):
            record = dict(
                staff_id=staff + {4: 1, 6: 2, 7: 3, 8: 4, 9: 5, 10: 6}.get(n, 0),
                acting_shop_id=2 if n in (1, 6, 8) else None,
                shop_id=2 if n in (2, 7) else 1,
                session_version=0 if n == 3 else 1,
                ip="127.0.0.1",
                csrf="private",
                created_at=n,
            )
            cache.set(key, "invalid" if n == 5 else json.dumps(record), ex=120)
        cache.sadd(index, *keys)
        cache.expire(index, 120)
        assert client.get(path).status_code == 401
        result = request(0)
        assert result.status_code == 200 and result.headers["cache-control"] == "no-store"
        assert [item["current"] for item in result.json()["items"]] == [True, False]
        assert "private" not in result.text and tokens[0] not in result.text

        def me(n: int):
            return client.get("/api/auth/me", headers={"cookie": "pb_session=" + tokens[n]})

        assert me(0).json()["shop_id"] == 1
        assert "staff.manage" in me(0).json()["permissions"]
        acting = me(1).json()
        assert acting["shop_id"] == 2 and acting["home_shop_id"] == 1
        assert not set(acting["permissions"]) & {"staff.manage", "backups.manage", "panels.secrets"}
        assert acting["child_features"]["card_payments"] is False
        assert me(6).json()["permissions"] == ["services.read"]
        assert me(6).json()["shop_id"] == 1
        assert "broadcast.send" not in me(7).json()["permissions"]
        assert me(8).json()["permissions"] == []
        assert me(9).json()["permissions"] == []
        for n in (2, 3, 4, 5):
            assert me(n).status_code == 401
            assert request(n).status_code == 401
        headers = {"cookie": "pb_session=" + tokens[0]}

        def admin(route: str, n: int = 0):
            return client.get("/api/admin/" + route, headers={"cookie": "pb_session=" + tokens[n]})

        assert admin("system/builds?branch=dev").json()["error"] == "github_unreachable"
        assert admin("system/builds?branch=%20").status_code == 422
        assert admin("system/builds", 10).status_code == 403
        assert admin("readiness", 10).status_code == 403
        checks = {item["key"]: item["ok"] for item in admin("readiness").json()["checks"]}
        assert checks["payments"] and checks["panels"] and checks["terms"] and not checks["support"]
        assert not admin("readiness", 1).json()["checks"][3]["ok"]
        assert client.get("/api/admin/dashboard").status_code == 401
        assert admin("dashboard?badges=invalid").status_code == 422
        assert admin("dashboard?badges=true").json() == {"open_tickets": 1, "pending_receipts": 1}
        assert admin("dashboard?badges=1", 1).json() == {"open_tickets": 0, "pending_receipts": 0}
        for user in (6, 8, 9):
            assert admin("dashboard", user).status_code == 403
        assert admin("dashboard?badges=true", 10).json() == {}
        scoped = admin("dashboard", 10).json()
        assert set(scoped) == {"active_services", "spent_month", "orders_month", "reseller"}
        assert scoped["reseller"]["discount_percent"] == 13
        assert scoped["spent_month"] == 125 and scoped["orders_month"] == 2
        assert scoped["reseller"]["balance"] == 80 and scoped["reseller"]["sub_resellers"] == 1
        for period, slots in [("24h", 24), ("7d", 7), ("30d", 30), ("90d", 90), ("bad", 30)]:
            response = admin("dashboard?range=" + period)
            assert response.status_code == 200, response.text
            report = response.json()
            assert report["range"] == ("30d" if period == "bad" else period)
            assert len(report["range_series"]) == slots and len(report["series"]) == 30
            assert report["customers"] == report["customers_today"] == 1
            assert report["active_services"] == 2
            assert report["revenue_today"] == 100 and report["revenue_week"] == 125
            assert sum(p["revenue"] for p in report["range_series"]) == sum(
                c["revenue"] for c in report["categories"]
            )
            assert [p["name"] for p in report["panels"]] == ["local"]
            if period == "24h":
                assert report["range_series"][0]["revenue"] == 100
                assert report["previous_revenue"] == 25
        assert admin("dashboard", 1).json()["revenue_today"] == 999
        accounts = admin("panel-accounts?q=CHILD&status=active").json()["items"]
        assert len(accounts) == 1 and accounts[0]["plan"] == "Account"
        assert accounts[0]["panel"] == "local" and accounts[0]["auto_renew"] is True
        assert "password_enc" not in accounts[0]
        assert admin("panel-accounts?q=foreign").json()["items"] == []
        assert admin("panel-accounts?q=%25").json()["items"] == []
        assert admin("panel-accounts?customer_id=14&limit=1&offset=1").json()["items"] == []
        assert admin("panel-accounts?limit=201").status_code == 422
        assert admin("panel-accounts", 10).status_code == 403
        assert admin("account-plans", 10).status_code == 403
        plans = admin("account-plans").json()
        assert [p["title"] for p in plans["items"]] == ["Account"]
        assert plans["panels"] == []
        page = admin("services?limit=1&sort=id").json()
        assert page["total"] == 2 and len(page["items"]) == 1
        service = page["items"][0]
        assert service["panel"] == "local" and service["customer"] == "علی · #12"
        assert service["branded_url"] == "https://example.org/s/test_token_1234"
        assert "sub_token" not in service
        assert admin("services/1").json() == {"service": service, "renew_link": None}
        assert admin("services/2?refresh=0").json()["renew_link"] == "https://t.me/demo?start=renew_2"
        assert admin("services/1?refresh=true").json()["error"] == "panel_refresh_requires_python"
        assert admin("services/1?refresh=invalid").status_code == 422
        assert admin("services/3").status_code == 404
        assert admin("services/4", 10).json()["renew_link"] is None
        assert admin("services/5", 10).status_code == 404
        assert admin("services/6", 10).status_code == 404
        one_service = {"items": [service], "total": 1}
        assert admin("services?q=https://example.org/s/test_token_1234").json() == one_service
        assert admin("services?q=https://panel.example/s/panel_token_123").json() == one_service
        assert admin("services?q=https://panel.example/s/panelXtoken_123").json()["total"] == 0
        assert admin("services?q=%25").json()["total"] == 0
        assert admin("services?retention=temporary&panel_id=1&customer_id=12").json() == one_service
        assert admin("services?retention=normal").json()["total"] == 1
        assert admin("services?retention=permanent").json()["total"] == 0
        assert admin("services?retention=held&offset=2").json() == {"items": [], "total": 1}
        assert admin("services?status=deleted").json()["total"] == 2
        child_services = admin("services?status=deleted", 10).json()
        assert child_services["total"] == 1 and child_services["items"][0]["customer_id"] == 14
        assert admin("services?status=deleted&customer_id=11", 10).json() == {"items": [], "total": 0}
        assert admin("services?status=bad").status_code == 422
        assert admin("services?sort=staff_note").status_code == 422
        assert admin("services", 6).status_code == 403
        assert admin("services", 10).json()["total"] == 2
        assert admin("services", 9).status_code == 403
        trials = admin("trial-users?filter=bought").json()
        assert trials["summary"] == {"trials": 1, "bought": 1, "rate": 100}
        assert trials["items"][0]["customer"]["id"] == 12
        assert admin("trial-users?filter=not_bought").json() == {"summary": trials["summary"], "items": []}
        assert admin("trial-users?limit=501").status_code == 422
        assert admin("trial-users", 10).status_code == 403
        customers = admin("customers?sort=id&limit=2").json()
        assert customers["total"] == 3 and [c["id"] for c in customers["items"]] == [11, 12]
        assert admin("customers?offset=9").json() == {"items": [], "total": 3}
        assert admin("customers?q=other").json()["total"] == 0
        assert admin("customers?q=%25").json()["total"] == 0
        assert admin("customers?q=@OWNER").json()["total"] == 1
        assert admin("customers?q=۱۲").json()["items"][0]["balance"] == 80
        assert admin("customers?tag=vip&risk=high&banned=1").json()["items"][0]["active_services"] == 2
        ending = admin("customers?segment=ending").json()
        assert ending["total"] == 1 and ending["items"][0]["active_accounts"] == 1
        assert ending["items"][0]["next_expiry"] is not None
        assert admin("customers?segment=active").json()["total"] == 2
        assert admin("customers?segment=invalid").status_code == 422
        assert admin("customers?sort=phone").status_code == 422
        assert admin("customers", 10).status_code == 403
        for path_name in ("orders", "payments"):
            assert admin(path_name + "?limit=0").status_code == 422
            assert admin(path_name + "?sort=wrong").json()["error"] == "bad_sort"
            assert admin(path_name + "?status=wrong").status_code == 422
            assert admin(path_name + "?offset=500").json()["items"] == []
            assert admin(path_name + "?customer_id=13").json()["total"] == 0
            assert admin(path_name, 1).json()["total"] == 1
        orders = admin("orders?sort=amount&limit=2", 10).json()
        assert orders["total"] == 2 and [o["id"] for o in orders["items"]] == [2, 1]
        assert orders["items"][0]["details"] == {"days": 7, "gb": 12}
        assert orders["items"][0]["account_username"] == "demo"
        assert orders["items"][0]["plan"] == "Account"
        assert orders["items"][1]["account_username"] is None
        assert admin("orders?group=accounts").json()["total"] == 1
        assert admin("orders?group=services&status=completed").json()["total"] == 2
        assert admin("payments", 10).status_code == 403
        payment = admin("payments?id=3&provider=demo").json()["items"][0]
        assert payment["has_receipt"] and payment["reviewable"] and not payment["voidable"]
        assert "private" not in str(payment) and "meta" not in payment

        def inbox():
            response = admin("inbox")
            assert response.status_code == 200, response.text
            return {item["type"]: item for item in response.json()["items"]}

        pending = inbox()
        assert set(pending) == {"payment", "ticket", "job", "order", "cancellation", "application"}
        assert pending["payment"]["customer"] == "@owner"
        assert pending["order"]["id"] == 6 and pending["application"]["id"] == 1
        assert pending["cancellation"]["customer"] == "علی · #12"
        assert admin("inbox", 10).json() == {"items": []}
        if writes:
            dismiss_url = "/api/admin/inbox/dismiss"
            secured = {**headers, "x-csrf-token": "private"}
            item = {"type": "ticket", "id": 2}
            assert client.post(dismiss_url, headers=headers, json=item).status_code == 403
            assert (
                client.post(dismiss_url, headers=secured, json={"type": "unknown", "id": 2}).status_code
                == 422
            )
            for _ in range(2):
                assert client.post(dismiss_url, headers=secured, json=item).json() == {"ok": True}
            assert set(inbox()) == set(pending) - {"ticket"}
            assert client.post("/api/admin/inbox/reset", headers=secured).json() == {"restored": 1}
            assert inbox() == pending
        else:
            assert client.post("/api/admin/inbox/reset", headers=headers).status_code == 404

        directory = admin("staff").json()
        assert directory["items"][0]["id"] == staff
        assert all("session_version" not in s and s["role"] != "merchant" for s in directory["items"])
        assert admin("staff", 1).status_code == 403
        assert admin("settlements", 6).status_code == 403
        assert admin("reseller-prices?plan_id=7&profile_id=8").json()["items"] == [
            {"id": 1, "plan_id": 7, "group_id": None, "profile_id": 8, "price": 321}
        ]
        assert admin("reseller-prices?group_id=1").json()["items"] == []
        summary = admin("settlements").json()
        assert summary["balances"] == [
            {"provider": "demo", "collected": 100, "settled": 60, "outstanding": 40}
        ]
        assert [r["id"] for r in summary["items"]] == [1]
        assert admin("payments/4/matches").status_code == 404
        assert admin("payments/1/matches?minutes=0").status_code == 422
        candidates = admin("payments/1/matches").json()["items"]
        assert [r["id"] for r in candidates] == [2]
        assert candidates[0]["created_at"].endswith("Z")
        invalid_page = client.get(
            "/api/admin/tickets?limit=0&offset=-1", headers={**headers, "x-request-id": "test-id-123"}
        )
        assert invalid_page.status_code == 422
        assert invalid_page.headers["x-request-id"] == "test-id-123"
        assert invalid_page.json() == {
            "error": "validation_error",
            "fields": ["limit", "offset"],
            "correlation_id": "test-id-123",
        }
        denied = client.get("/api/admin/jobs", headers={"x-request-id": "--------"})
        generated = denied.headers["x-request-id"]
        assert len(generated) == 32 and denied.json()["correlation_id"] == generated

        for resource in ("audit", "jobs"):
            assert client.get("/api/admin/" + resource).status_code == 401
            for user in (6, 7, 8, 9):
                assert admin(resource, user).status_code == 403
            for invalid in ("offset=-1", "limit=0", "limit=201", "offset=bad"):
                assert admin(resource + "?" + invalid).status_code == 422
            assert admin(resource + "?offset=99").json()["items"] == []
            assert admin(resource + "?limit=1").json()["total"] == 2
            assert admin(resource, 1).json()["items"][0]["id"] == (3 if resource == "audit" else 5)
        assert [d["id"] for d in admin("ticket-departments").json()["items"]] == [2, 1]
        assert admin("canned-replies", 10).status_code == 404
        assert len(admin("canned-replies?department_id=2").json()["items"]) == 1
        assert len(admin("canned-replies?department_id=1").json()["items"]) == 2
        assert admin("catalog", 6).status_code == 403
        catalog = admin("catalog").json()
        assert catalog["locations"] == [] and catalog["categories"] == []
        panel, stock = catalog["plans"]
        assert panel["services"] == 2 and "stock" not in panel
        assert stock["stock"] == {"sold": 1, "available": 1, "disabled": 0, "reserved": 0}
        assert admin("catalog", 1).json()["plans"][0]["stock"]["sold"] == 0
        assert admin("tickets", 6).status_code == 403
        assert admin("tickets?status=unknown").status_code == 422
        assert admin("tickets?assigned=none&priority=urgent&awaiting=true").json()["total"] == 1
        assert admin("tickets?department_id=0&awaiting=false").json()["total"] == 1
        assert admin("tickets?offset=4").json() == {"items": [], "total": 2}
        assert admin("tickets", 1).json()["items"][0]["id"] == 3
        assert admin("tickets/3").status_code == 404
        assert admin("tickets/1", 10).status_code == 404
        assert admin("tickets", 10).json()["total"] == 1
        own = admin("tickets/2", 10).json()
        assert own["customer"] == "علی · #12"
        assert [m["text"] for m in own["messages"]] == ["public"]
        assert own["messages"][0]["has_attachment"] and "attachment_file_id" not in own["messages"][0]
        assert len(admin("tickets/2").json()["messages"]) == 2
        stats = admin("tickets/stats").json()
        assert stats["avg_first_reply_minutes"] == 7 and stats["satisfaction_percent"] == 50
        own_stats = admin("tickets/stats", 10).json()
        assert own_stats["avg_first_reply_minutes"] == 5 and own_stats["satisfaction_percent"] == 100
        assert admin("tickets/stats", 1).json()["avg_first_reply_minutes"] is None
        export = admin("audit.csv")
        assert export.status_code == 200 and export.content.startswith(b"\xef\xbb\xbf")
        assert export.headers["content-disposition"].startswith('attachment; filename="audit-')
        rows = list(csv.DictReader(io.StringIO(export.content.decode("utf-8-sig"))))
        assert [r["id"] for r in rows] == ["2", "1"]
        assert rows[0]["entity"] == "'=cell"
        assert admin("audit.csv", 6).status_code == 403
        filtered = admin("audit?action=shop.&entity=shop&entity_id=1&actor_id=42").json()
        assert filtered["total"] == 1 and filtered["items"][0]["id"] == 1
        assert admin("audit?actor_id=42").json()["total"] == 1
        assert admin("audit?action=" + "a" * 65).status_code == 422
        assert admin("jobs?status=bogus").status_code == 422
        jobs = admin("jobs?status=queued").json()
        assert jobs["total"] == 1 and jobs["counts"]["dead"] == 1 and jobs["counts"]["paused"] == 0
        assert len(jobs["counts"]) == 8 and "payload" not in jobs["items"][0]
        assert "claim_token" not in jobs["items"][0]

        def change(route: str, n: int = 0, queue: str | None = None):
            return client.post(
                "/api/admin/jobs/" + route,
                headers={"cookie": "pb_session=" + tokens[n], "x-csrf-token": "private"},
                json={"queue": queue},
            )

        if writes:
            assert client.post("/api/admin/jobs/1/cancel", headers=headers).status_code == 403
            assert change("1/cancel", 7).status_code == 403
            assert change("3/cancel").status_code == 404
            assert change("1/retry").status_code == 409
            assert change("2/cancel").status_code == 409
            assert change("3/cancel", 1).status_code == 409
            assert change("retry-dead", 1, "notify").json() == {"retried": 1}
            assert change("clear-dead", 1, "notify").json() == {"cleared": 1}
            assert admin("jobs?status=canceled", 1).json()["items"][0]["id"] == 5
            assert admin("jobs?status=queued", 1).json()["items"][0]["id"] == 4
            assert admin("audit?entity=job", 1).json()["total"] == 2
            assert change("clear-dead", queue="a" * 33).status_code == 422
            assert change("retry-dead", queue="unrelated").json() == {"retried": 0}
            assert change("clear-dead", queue="unrelated").json() == {"cleared": 0}
            # The test schema deliberately rejects the audit insert for this queue.
            assert change("retry-dead", queue="rollback").status_code == 503
            assert admin("jobs?status=dead").json()["total"] == 1
            assert change("2/retry").json() == {"ok": True}
            assert change("2/retry").status_code == 409
            assert change("1/cancel").json() == {"ok": True}
            assert change("1/cancel").status_code == 409
            assert admin("audit?entity=job").json()["total"] == 4
            assert admin("jobs?status=canceled").json()["total"] == 1
            assert admin("jobs?status=running", 1).json()["total"] == 1
        else:
            assert change("1/cancel").status_code == 404
        note = "/api/admin/services/1/note"
        keep = "/api/admin/services/1/keep"
        account_note = "/api/admin/panel-accounts/1/note"
        if writes:
            assert client.put(note, headers=headers, json={}).status_code == 403
            assert (
                client.put(note, headers={**secured, "origin": "https://other.invalid"}, json={}).status_code
                == 403
            )
            assert client.put(note, headers=secured, json={"note": "آ" * 256}).status_code == 422
            assert (
                client.put(note, headers=secured, json={"note": "  تست  "}).json()["service"]["staff_note"]
                == "تست"
            )
            assert client.put(note, headers=secured, json={"note": "rollback"}).status_code == 503
            assert admin("services/1").json()["service"]["staff_note"] == "تست"
            assert (
                client.put(note, headers=secured, json={"note": " "}).json()["service"]["staff_note"] is None
            )
            assert client.put(note.replace("/1/", "/3/"), headers=secured, json={}).status_code == 404
            denied = {**secured, "cookie": "pb_session=" + tokens[10]}
            assert client.put(note, headers=denied, json={}).status_code == 403
            assert client.put(keep, headers=secured, json={"days": 1, "forever": True}).status_code == 422
            assert client.put(keep, headers=secured, json={"extend": True}).status_code == 422
            extended = client.put(keep, headers=secured, json={"days": 2, "extend": True}).json()["service"]
            assert extended["keep_until"] > service["keep_until"] and not extended["cleanup_exempt"]
            held = client.put(keep, headers=secured, json={"forever": True}).json()["service"]
            assert held["cleanup_exempt"] and held["keep_until"] is None
            conflict = client.put(keep, headers=secured, json={"days": 2, "extend": True})
            assert conflict.status_code == 409 and conflict.json()["error"] == "keep_not_temporary"
            assert not client.put(keep, headers=secured, json={}).json()["service"]["cleanup_exempt"]
            assert admin("audit?entity=service").json()["total"] == 5
            assert client.put(account_note, headers=denied, json={}).status_code == 403
            assert client.put(account_note.replace("/1/", "/2/"), headers=secured, json={}).status_code == 404
            item = client.put(account_note, headers=secured, json={"note": " a "}).json()["item"]
            assert item == {**accounts[0], "note": "a"}
            assert admin("audit?entity=panel_account").json()["total"] == 1
        else:
            for endpoint in (note, keep, account_note):
                assert client.put(endpoint, headers=headers, json={}).status_code == 404
        customer_url = "/api/admin/customers/11"
        again = customer_url + "/trial-again"
        if writes:
            assert client.patch(customer_url, headers=headers, json={}).status_code == 403
            assert client.patch(customer_url, headers=denied, json={}).status_code == 403
            assert client.patch(customer_url, headers=secured, json={"risk": "x"}).status_code == 422
            assert client.patch(customer_url, headers=secured, json={"is_test": None}).status_code == 422
            foreign = {"hidden_panel_ids": [2], "note": "wrong"}
            assert client.patch(customer_url, headers=secured, json=foreign).status_code == 404
            patch = {"tags": ["ب" * 26], "hidden_panel_ids": [1, 1], "risk": "high", "is_test": True}
            customer = client.patch(customer_url, headers=secured, json=patch).json()["customer"]
            assert customer["hidden_panel_ids"] == [1] and customer["tags"] == ["ب" * 24]
            assert customer["is_test"] and customer["risk"] == "high" and customer["note"] is None
            reset = {"risk": None, "card_trust": None, "hidden_panel_ids": None}
            customer = client.patch(customer_url, headers=secured, json=reset).json()["customer"]
            assert customer["risk"] == "none" and customer["card_trust"] == "normal"
            assert customer["hidden_panel_ids"] == [] and customer["is_test"]
            assert client.post(again, headers=secured).json() == {"ok": True}
            assert client.post(again, headers=secured).json()["error"] == "trial_not_used"
            child = again.replace("/11/", "/13/")
            assert client.post(child, headers=secured).status_code == 404
            merchant = {**secured, "cookie": "pb_session=" + tokens[7]}
            assert client.post(child, headers=merchant).json() == {"ok": True}
            assert admin("audit?entity=customer").json()["total"] == 3
        else:
            # Customer detail remains readable even when its PATCH handler is disabled.
            disabled = client.patch(customer_url, headers=headers, json={})
            assert disabled.status_code == 405, (disabled.status_code, disabled.text)
            allowed = {method.strip() for method in disabled.headers["allow"].split(",")}
            assert "GET" in allowed and "PATCH" not in allowed
            assert client.post(again, headers=headers).status_code == 404
        logout = "/api/auth/logout"
        assert client.post(logout, headers=headers).status_code == 403
        assert client.post(logout, headers={**headers, "x-csrf-token": "invalid"}).status_code == 403
        assert request(0).status_code == 200
        signed_out = client.post(logout, headers={**headers, "x-csrf-token": "private"})
        assert signed_out.status_code == 200 and len(signed_out.headers.get_list("set-cookie")) == 2
        assert not cache.sismember(index, keys[0])
        assert request(1).status_code == 200
        if writes:
            kept = {"cookie": "pb_session=" + tokens[1], "x-csrf-token": "private"}
            result = client.delete("/api/auth/sessions/others", headers=kept)
            assert result.json() == {"revoked": 2}
            assert request(1).status_code == 200
            assert request(7).status_code == 200
            assert not cache.exists(keys[2], keys[3])
        assert request(0).status_code == 401
    finally:
        cache.delete(index, *keys)
        cache.close()


def probe(root: Path, db: str, redis: str, expected: int, staff: int = 0, writes: bool = False) -> None:
    env = dict(
        os.environ,
        ENVIRONMENT="test",
        PAURUBOT_GITHUB_REPO="offline",
        PAURU_RUST_LOGIN="1" if writes else "0",
        PUBLIC_URL="http://127.0.0.1",
        LOGIN_MAX_ATTEMPTS="1",
        LOGIN_LOCK_SECONDS="30",
        SESSION_TTL_SECONDS="120",
        PAURU_RUST_INBOX_WRITES="1" if writes else "0",
        PAURU_RUST_CUSTOMER_WRITES="1" if writes else "0",
        PAURU_RUST_SERVICE_WRITES="1" if writes else "0",
        PAURU_RUST_JOB_WRITES="1" if writes else "0",
        DATABASE_URL=db,
        REDIS_URL=redis,
        PAURU_RUST_PORT="0",
        FRONTEND_DIR=str(root),
    )
    env.pop("PAURU_RUST_STATEMENT_MS", None)
    if writes:
        env.update(PAURU_RUST_STATEMENT_MS="2400", PAURU_RUST_DB_CONNECTIONS="3")
    with subprocess.Popen([sys.argv[1]], env=env, stderr=subprocess.PIPE, text=True) as proc:
        try:
            assert proc.stderr
            address = proc.stderr.readline().strip().split()[-1]
            assert address.startswith("127.0.0.1:")
            with httpx.Client(base_url=f"http://{address}", trust_env=False) as client:
                assert client.get("/healthz").json() == {"status": "ok", "version": __version__}
                assert client.get("/readyz").status_code == expected
                if expected != 200:
                    return
                assert client.get("/api/setup/status").json() == {"setup_required": False}
                sessions(client, redis, staff, writes)
                login = "/api/auth/login"
                credentials = {"username": f" User{staff} ", "password": f"test-only-{staff}"}
                if not writes:
                    assert client.post(login, json=credentials).status_code == 404
                else:
                    denied = client.post(login, json=credentials, headers={"origin": "https://other.invalid"})
                    assert denied.status_code == 403 and denied.json()["error"] == "bad_origin"
                    signed = client.post(login, json=credentials, timeout=25)
                    assert signed.status_code == 200 and signed.json()["id"] == staff, signed.text
                    assert "HttpOnly" in signed.headers.get_list("set-cookie")[0]
                    assert client.get("/api/auth/me").json() == signed.json()
                    assert client.get("/api/admin/dashboard").json()["customers"] == 1
                    csrf = signed.json()["csrf_token"]
                    secured = {"x-csrf-token": csrf}
                    switch = "/api/auth/switch-shop"
                    assert client.post(switch, json={"shop_id": 2}).status_code == 403
                    assert client.post(switch, headers=secured, json={"shop_id": 99}).status_code == 404
                    assert client.post(switch, headers=secured, json={"shop_id": 2}).json()["shop_id"] == 2
                    assert client.get("/api/admin/dashboard").json()["revenue_today"] == 999
                    assert client.post("/api/auth/exit-shop", headers=secured).json()["shop_id"] == 1
                    assert client.get("/api/admin/dashboard").json()["revenue_today"] == 100
                    assert client.delete("/api/auth/sessions/others").status_code == 403
                    assert client.delete("/api/auth/sessions/others", headers=secured).json() == {
                        "revoked": 0
                    }
                    assert client.post("/api/auth/logout", headers={"x-csrf-token": csrf}).status_code == 200
                    assert client.get("/api/auth/me").status_code == 401
                    assert (
                        client.post(login, json={**credentials, "password": "wrong"}, timeout=25).status_code
                        == 401
                    )
                    locked = client.post(login, json=credentials)
                    assert locked.status_code == 429 and int(locked.headers["retry-after"]) > 0
                assert client.get("/").headers["location"] == "/admin/"
                assert client.get("/admin/users").text == "admin"
                assert client.get("/app/").text == "app"
                assert client.get("/assets/main.js").headers["content-type"] == "application/javascript"
                assert client.get("/assets/escape.js").status_code == 404
                assert client.get("/app/icon-192.png").content == b"new"
                manifest = client.get("/app/manifest.webmanifest").json()
                assert manifest["name"] == "Shop" and manifest["icons"][0]["src"] == "icon-192.png?v=2"
                for host, code in [("EXAMPLE.ORG", 200), ("unknown.org", 404), ("localhost", 404)]:
                    assert client.get("/internal/tls-ask", params={"domain": host}).status_code == code
        finally:
            proc.terminate()
            proc.wait(timeout=5)


async def main() -> None:
    db = os.environ["DATABASE_URL"].replace("postgresql+asyncpg://", "postgresql://")
    redis = os.environ["REDIS_URL"]
    url = urlsplit(db)
    if url.hostname not in {"127.0.0.1", "localhost"} or not url.path.endswith("_test") or url.query:
        raise ValueError("Use a local *_test database without query parameters")
    if urlsplit(redis).hostname not in {"127.0.0.1", "localhost"}:
        raise ValueError("Use local Redis")
    schema = "rust_" + uuid4().hex
    conn = await asyncpg.connect(db)
    try:
        async with conn.transaction():
            await conn.execute(f"CREATE SCHEMA {schema}; SET LOCAL search_path TO {schema}")
            await conn.execute("""
                CREATE TABLE alembic_version(version_num varchar PRIMARY KEY);
                CREATE TABLE shop_domains(host text);
                INSERT INTO shop_domains VALUES ('example.org');
                CREATE TABLE staff(id bigint PRIMARY KEY,shop_id bigint,is_active bool,session_version int,role text,username text,display_name text,reseller_profile_id bigint);
                ALTER TABLE staff ADD COLUMN password_hash text;
                CREATE TABLE reseller_profiles(id bigint,shop_id bigint,is_active bool,expires_at timestamptz,permissions json,parent_id bigint);
                INSERT INTO reseller_profiles VALUES(1,1,true,NULL,'["services.read","staff.manage"]',NULL),(2,1,true,now()-interval '1 day','["services.read"]',NULL),(3,2,true,NULL,'["services.read"]',NULL);
                ALTER TABLE reseller_profiles ADD COLUMN customer_id bigint;
                INSERT INTO reseller_profiles VALUES (4,1,true,NULL,'["tickets.read","tickets.reply","dashboard.view","orders.read","services.read"]',NULL,12);
                CREATE TABLE ticket_departments(id bigint,shop_id bigint,title text,sort int,is_active bool,log_chat_id bigint,log_thread_id bigint);
                INSERT INTO ticket_departments(id,shop_id,title,sort) VALUES(1,1,'Sales',2),(2,1,'Help',1),(3,2,'Child',0);
                CREATE TABLE canned_replies(id bigint,shop_id bigint,title text,text text,sort int,department_id bigint);
                INSERT INTO canned_replies VALUES(1,1,'Hi','hello',0,NULL),(2,1,'Sale','price',1,1),(3,2,'Other','x',1,NULL);
                CREATE TABLE locations(id bigint,shop_id bigint,title text,sort int,flag text,is_active bool);
                CREATE TABLE categories(id bigint,shop_id bigint,title text,sort int,parent_id bigint,is_active bool);
                CREATE TABLE plans(id bigint PRIMARY KEY,shop_id bigint,title text,description text,category_id bigint,location_id bigint,panel_id bigint,
                  price bigint,days int,data_gb int,ip_limit int,audience text,renewable bool,sort int,is_active bool,button_style json,on_hold bool,
                  panel_options json,username_prefix text,addons json,delivery text,renew_mode text);
                INSERT INTO plans(id,shop_id,title,sort,delivery) VALUES (1,1,'Stock',2,'stock'),(2,1,'Panel',1,'panel'),(3,2,'Other',1,'stock');
                CREATE TABLE services(shop_id bigint,plan_id bigint);
                INSERT INTO services VALUES(1,2),(1,2),(2,2);
                CREATE TABLE stock_items(shop_id bigint,plan_id bigint,status text,payload_enc text);
                INSERT INTO stock_items VALUES(1,1,'sold','hidden'),(1,1,'available','hidden'),(2,1,'sold','hidden');
                ALTER TABLE staff ADD COLUMN telegram_id bigint, ADD COLUMN created_at timestamptz, ADD COLUMN last_login_at timestamptz;
                CREATE TABLE reseller_prices(id bigint,shop_id bigint,plan_id bigint,profile_id bigint,group_id bigint,price bigint);
                INSERT INTO reseller_prices VALUES(1,1,7,8,NULL,321),(2,2,7,8,NULL,999);
                CREATE TABLE ledger_accounts(shop_id bigint,kind text,code text,balance bigint);
                INSERT INTO ledger_accounts VALUES(1,'gateway','gateway:demo',-40),(2,'gateway','gateway:demo',-900);
                CREATE TABLE settlements(id bigint,shop_id bigint,provider text,amount bigint,reference text,note text,staff_id bigint,created_at timestamptz);
                INSERT INTO settlements(id,shop_id,provider,amount) VALUES(1,1,'demo',60),(2,2,'demo',900);
                CREATE TABLE payments(id bigint,shop_id bigint,customer_id bigint,provider text,status text,amount bigint,currency text,created_at timestamptz,expires_at timestamptz);
                INSERT INTO payments VALUES(1,1,11,'demo','paid',100,'IRT',now(),NULL),
                  (2,1,12,'demo','pending',100,'IRT',now(),NULL),(3,1,11,'demo','verifying',100,'IRT',now(),now()-interval '1 hour'),
                  (4,2,13,'demo','pending',100,'IRT',now(),NULL),(5,1,11,'demo','pending',100,'USD',now(),NULL);
                CREATE TABLE customers(id bigint,shop_id bigint,username text,first_name text,telegram_id bigint);
                INSERT INTO customers VALUES(11,1,'owner',NULL,22),(12,1,NULL,'علی',-1),(13,2,'other',NULL,24);
                ALTER TABLE customers ADD COLUMN created_at timestamptz DEFAULT now();
                ALTER TABLE services ADD COLUMN customer_id bigint DEFAULT 12, ADD COLUMN status text DEFAULT 'active';
                ALTER TABLE ledger_accounts ADD COLUMN customer_id bigint;
                INSERT INTO ledger_accounts VALUES(1,'wallet','wallet:12',80,12);
                ALTER TABLE reseller_profiles ADD COLUMN billing_mode text DEFAULT 'prepaid',
                  ADD COLUMN billing_debt bigint DEFAULT 0, ADD COLUMN credit_limit bigint DEFAULT 0,
                  ADD COLUMN suspended_at timestamptz, ADD COLUMN discount_override int, ADD COLUMN group_id bigint;
                CREATE TABLE reseller_groups(id bigint,shop_id bigint,is_active bool,discount_percent int);
                INSERT INTO reseller_groups VALUES(7,1,true,13),(8,2,true,90);
                UPDATE reseller_profiles SET group_id=7 WHERE id=4;
                INSERT INTO reseller_profiles(id,shop_id,customer_id,parent_id) VALUES(5,1,14,4),(6,2,13,4);
                CREATE TABLE panels(id bigint,shop_id bigint,name text,kind text,is_active bool,is_healthy bool,health_checked_at timestamptz);
                INSERT INTO panels VALUES(1,1,'local','demo',true,true,now()),(2,2,'other','demo',true,false,NULL);
                CREATE TABLE orders(id bigint,shop_id bigint,customer_id bigint,plan_id bigint,status text,amount bigint,completed_at timestamptz);
                INSERT INTO orders VALUES(1,1,12,1,'completed',100,now()-interval '23 hours 55 minutes'),
                  (2,1,14,NULL,'completed',25,now()-interval '25 hours'),(3,2,13,3,'completed',999,now()-interval '1 minute'),
                  (4,1,11,2,'pending',500,NULL),(5,1,11,2,'completed',50,now()-interval '8 days');
                ALTER TABLE payments ADD COLUMN duplicate_of_id bigint, ADD COLUMN updated_at timestamptz DEFAULT now();
                ALTER TABLE services ADD COLUMN id bigserial, ADD COLUMN label text, ADD COLUMN panel_username text;
                ALTER TABLE orders ADD COLUMN error text, ADD COLUMN updated_at timestamptz DEFAULT now();
                INSERT INTO orders(id,shop_id,customer_id,status,amount,updated_at)
                    VALUES(6,1,11,'failed',100,now()),(7,1,11,'refunded',100,now()-interval '10 days');
                INSERT INTO customers VALUES(14,1,'child',NULL,-2,now());
                ALTER TABLE services ADD COLUMN panel_id bigint;
                CREATE TABLE account_plans(id bigint,shop_id bigint,title text,panel_id bigint);
                CREATE TABLE panel_accounts(id bigint,shop_id bigint,customer_id bigint,username text,panel_id bigint,plan_id bigint);
                INSERT INTO account_plans VALUES (1,1,'Account',1),(2,2,'Foreign',2);
                ALTER TABLE account_plans ADD COLUMN category_id bigint, ADD COLUMN description text,
                    ADD COLUMN role_id int, ADD COLUMN data_gb int, ADD COLUMN max_users int, ADD COLUMN days int,
                    ADD COLUMN price bigint, ADD COLUMN gb_price bigint, ADD COLUMN user_price bigint,
                    ADD COLUMN day_price bigint, ADD COLUMN gb_min int, ADD COLUMN gb_max int,
                    ADD COLUMN days_min int, ADD COLUMN days_max int, ADD COLUMN renew_packages_enabled bool,
                    ADD COLUMN renew_packages json, ADD COLUMN renew_custom_enabled bool, ADD COLUMN renew_mode text,
                    ADD COLUMN renewable bool, ADD COLUMN audience text, ADD COLUMN discounts_allowed bool,
                    ADD COLUMN reseller_discount bool, ADD COLUMN sort int, ADD COLUMN is_active bool;
                INSERT INTO panel_accounts VALUES (1,1,14,'demo',1,1),(2,2,13,'foreign',2,NULL);
                ALTER TABLE shop_domains ADD COLUMN shop_id bigint DEFAULT 1, ADD COLUMN for_links bool DEFAULT true,
                    ADD COLUMN status text DEFAULT 'ok';
                ALTER TABLE services ADD COLUMN expire_at timestamptz, ADD COLUMN is_trial bool DEFAULT true,
                    ADD COLUMN data_limit bigint, ADD COLUMN used_bytes bigint, ADD COLUMN subscription_url text,
                    ADD COLUMN disabled_reason text, ADD COLUMN staff_note text, ADD COLUMN synced_at timestamptz,
                    ADD COLUMN created_at timestamptz DEFAULT now(), ADD COLUMN keep_until timestamptz,
                    ADD COLUMN cleanup_exempt bool DEFAULT false, ADD COLUMN cleanup_warned_at timestamptz,
                    ADD COLUMN sub_token text;
                INSERT INTO services(shop_id,customer_id,status,is_trial)
                    VALUES (1,14,'deleted',false),(1,11,'deleted',false),(2,14,'deleted',false);
                UPDATE services SET panel_id=1,keep_until=now()+interval '1 day',sub_token='test_token_1234',
                    subscription_url='https://panel.example/sub/panel_token_123?a=1' WHERE id=1;
                ALTER TABLE panel_accounts ADD COLUMN data_limit bigint, ADD COLUMN max_users int,
                    ADD COLUMN used_bytes bigint, ADD COLUMN users_count int, ADD COLUMN panel_status text,
                    ADD COLUMN synced_at timestamptz, ADD COLUMN note text, ADD COLUMN created_at timestamptz,
                    ADD COLUMN auto_renew json DEFAULT '{"enabled":true}', ADD COLUMN password_enc text;
                ALTER TABLE panel_accounts ADD COLUMN expire_at timestamptz DEFAULT now(), ADD COLUMN status text DEFAULT 'active';
                ALTER TABLE customers ADD COLUMN phone text, ADD COLUMN locale text, ADD COLUMN is_banned bool DEFAULT false,
                    ADD COLUMN ban_reason text, ADD COLUMN tags json, ADD COLUMN note text, ADD COLUMN color text,
                    ADD COLUMN risk text, ADD COLUMN card_trust text, ADD COLUMN hidden_panel_ids json,
                    ADD COLUMN last_seen_at timestamptz, ADD COLUMN blocked_bot_at timestamptz,
                    ADD COLUMN referrer_id bigint, ADD COLUMN is_test boolean;
                UPDATE customers SET tags='["vip"]',risk='high',is_banned=true WHERE id=12;
                ALTER TABLE orders ADD COLUMN kind text DEFAULT 'purchase',ADD COLUMN params json DEFAULT '{}',
                  ADD COLUMN service_id bigint,ADD COLUMN base_price bigint,ADD COLUMN reseller_discount bigint,
                  ADD COLUMN code_discount bigint,ADD COLUMN source text,ADD COLUMN created_at timestamptz DEFAULT now(),
                  ADD COLUMN paid_at timestamptz;
                UPDATE orders SET kind='account_renew',params='{"renew":{"gb":"12","days":7},"account_id":1}' WHERE id=2;
                UPDATE orders SET params='{"account_id":2}' WHERE id=1;
                ALTER TABLE payments ADD COLUMN purpose text, ADD COLUMN order_id bigint,ADD COLUMN provider_amount bigint,
                  ADD COLUMN provider_currency text,ADD COLUMN provider_tx_id text,ADD COLUMN receipt_text text,
                  ADD COLUMN review_note text,ADD COLUMN paid_at timestamptz,ADD COLUMN fulfilled_at timestamptz,
                  ADD COLUMN reviewed_at timestamptz,ADD COLUMN failure_reason text,ADD COLUMN meta json DEFAULT '{}',
                  ADD COLUMN receipt_file_id text;
                UPDATE payments SET meta='{"late_tx":"private"}',receipt_file_id='private' WHERE id=3;
                CREATE TABLE inbox_dismissals(staff_id bigint,item_type text,item_id bigint,created_at timestamptz,
                  UNIQUE(staff_id,item_type,item_id));
                CREATE TABLE reseller_applications(id bigint,shop_id bigint,status text,created_at timestamptz);
                INSERT INTO reseller_applications VALUES (1,1,'pending',now()),(2,2,'pending',now());
                CREATE TABLE cancellation_requests(id bigint,shop_id bigint,customer_id bigint,service_id bigint,
                  status text,reason text,quoted_refund bigint,created_at timestamptz);
                INSERT INTO cancellation_requests VALUES (1,1,12,1,'pending','cancel',40,now()),(2,1,13,3,'pending',NULL,0,now());
                CREATE TABLE tickets(id bigint PRIMARY KEY,shop_id bigint,customer_id bigint,status text,subject text,source text,
                  department_id bigint,priority text,is_complaint bool,assigned_staff_id bigint,
                  last_customer_at timestamptz,last_staff_at timestamptz,created_at timestamptz,updated_at timestamptz,service_context json,service_id bigint);
                INSERT INTO tickets(id,shop_id,customer_id,status,priority,last_customer_at,created_at,updated_at)
                 VALUES (1,1,11,'closed','low',now(),now(),now()),(2,1,12,'open','urgent',now(),now(),now()),(3,2,13,'answered','high',NULL,now(),now());
                CREATE TABLE ticket_messages(id bigint,ticket_id bigint,author_type text,author_id bigint,text text,attachment_kind text,
                  is_internal bool,created_at timestamptz,reaction text,attachment_expired bool,attachment_file_id text,attachment_size int);
                INSERT INTO ticket_messages(id,ticket_id,author_type,text,is_internal,created_at,reaction,attachment_file_id)
                 VALUES (1,2,'staff','internal note',true,now(),NULL,NULL),
                 (2,2,'staff','public',false,now()+interval '5 minutes','up','hidden'),
                 (3,1,'staff','reply',false,now()+interval '9 minutes','down',NULL);
                CREATE TABLE shops(id bigint, parent_id bigint,own_mode text,title text,bot_username text);
                INSERT INTO shops VALUES (1,NULL,NULL,'Main',NULL),(2,1,'partner_panels','Child',NULL);
                CREATE TABLE audit_log(id bigserial,shop_id bigint,actor_type text,actor_id bigint,action text,entity text,entity_id bigint,before json,after json CHECK ((after->>'queue') IS DISTINCT FROM 'rollback'),ip text,created_at timestamptz);
                INSERT INTO audit_log VALUES (1,1,'staff',42,'shop.edit','shop',1,NULL,'{}',NULL,now()),(2,1,'system',42,'job.done','=cell',1,NULL,NULL,NULL,now()),(3,2,'staff',42,'shop.edit','shop',2,NULL,NULL,NULL,now());
                ALTER TABLE shops ADD COLUMN reseller_profile_id bigint;
                UPDATE shops SET reseller_profile_id=4 WHERE id=2;
                CREATE TABLE trial_grants(id bigint,shop_id bigint,customer_id bigint,generation int);
                INSERT INTO trial_grants VALUES(1,1,11,4),(2,1,11,3),(3,2,13,4);
                ALTER TABLE audit_log ADD COLUMN correlation_id text,
                    ADD CHECK ((after->>'staff_note') IS DISTINCT FROM 'rollback');
                ALTER TABLE services ADD COLUMN updated_at timestamptz;
                ALTER TABLE panel_accounts ADD COLUMN updated_at timestamptz;
                ALTER TABLE panels ADD COLUMN national_mode bool DEFAULT false, ADD COLUMN options json;
                UPDATE shops SET bot_username='@demo' WHERE id=1;
                UPDATE services SET is_trial=false,panel_id=1 WHERE id=2;
                ALTER SEQUENCE audit_log_id_seq RESTART WITH 10;
                CREATE TABLE jobs(id bigint,shop_id bigint,queue text,kind text,status text,attempts int,max_attempts int,run_at timestamptz,last_error text,created_at timestamptz,finished_at timestamptz,payload json,claim_token text,lease_until timestamptz,updated_at timestamptz);
                INSERT INTO jobs(id,shop_id,status,created_at) VALUES (1,1,'queued',now()),(2,1,'dead',now()),(3,2,'running',now());
                INSERT INTO jobs(id,shop_id,queue,status) VALUES (4,2,'notify','dead'),(5,2,'notify','failed');
                UPDATE jobs SET queue='rollback' WHERE id=2;
                CREATE TABLE partner_bot_configs(shop_id bigint,parent_shop_id bigint,hold_sales bool,allowed_gateways json);
                INSERT INTO partner_bot_configs VALUES(2,1,true,'["stars"]');
                CREATE TABLE shop_settings(shop_id int,key text,value jsonb);
                INSERT INTO shop_settings VALUES (1,'stars_enabled','true'),(1,'trial_generation','4');
                INSERT INTO shop_settings VALUES (1,'child_bot_default_features','{"broadcasts":false}'),(2,'child_bot_features','{"card_payments":true}'),(1,'install_app',
                    '{"name":"Shop","revision":"2","icons":{"icon-192.png":"bmV3"}}');
            """)
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ["app", "admin", "assets"]:
                (root / name).mkdir()
                (root / name / "index.html").write_text(name)
            (root / "assets/main.js").write_text("ok")
            (root / "assets/escape.js").symlink_to(root / "app/index.html")
            (root / "app/icon-192.png").write_bytes(b"old")
            (root / "app/manifest.webmanifest").write_text('{"icons":[{"src":"icon-192.png"}]}')
            dsn = db + "?options=-csearch_path%3D" + schema
            probe(root, dsn, redis, 503)
            for head in ScriptDirectory.from_config(alembic_config()).get_heads():
                await conn.execute(f"INSERT INTO {schema}.alembic_version VALUES ($1)", head)
            staff = uuid4().int % (2**62) + 1
            await conn.execute(
                f"""INSERT INTO {schema}.staff(id,shop_id,is_active,session_version,role,reseller_profile_id) VALUES
               ($1::bigint,1,true,1,'owner',NULL),($1+1,1,false,1,'owner',NULL),
               ($1+2,1,true,1,'reseller',1),($1+3,2,true,1,'merchant',NULL),
               ($1+4,1,true,1,'reseller',2),($1+5,1,true,1,'reseller',3),($1+6,1,true,1,'reseller',4)""",
                staff,
            )
            await conn.execute(
                f"UPDATE {schema}.staff SET username=$1,password_hash=$2 WHERE id=$3",
                f"user{staff}",
                PasswordHasher(parallelism=1).hash(f"test-only-{staff}"),
                staff,
            )
            # Exercise the actual connection settings through the readiness query.
            await conn.execute(f"ALTER TABLE {schema}.alembic_version RENAME TO versions")
            for ms, writes in [(2500, False), (2400, True)]:
                await conn.execute(
                    f"""CREATE OR REPLACE VIEW {schema}.alembic_version AS
                    SELECT version_num FROM {schema}.versions
                    WHERE current_setting('default_transaction_read_only') = 'on'
                    AND (SELECT setting FROM pg_settings WHERE name='statement_timeout') = '{ms}'"""
                )
                probe(root, dsn, redis, 200, staff, writes=writes)
            grants = await conn.fetch(f"SELECT generation FROM {schema}.trial_grants ORDER BY id")
            assert [g["generation"] for g in grants] == [-1, 3, -3]
            probe(root, dsn, "redis://127.0.0.1:1", 503)
    finally:
        await conn.execute(f"DROP SCHEMA IF EXISTS {schema} CASCADE")
        await conn.close()
    print("HTTP smoke checks passed")


if __name__ == "__main__":
    asyncio.run(main())
