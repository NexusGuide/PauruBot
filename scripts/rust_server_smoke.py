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
from redis import Redis

from paurubot import __version__
from paurubot.db.migrate import alembic_config


def sessions(client: httpx.Client, url: str, staff: int) -> None:
    cache = Redis.from_url(url)
    index = f"staff_sessions:{staff}"
    tokens = [uuid4().hex for _ in range(10)]
    keys = ["session:" + sha256(t.encode()).hexdigest() for t in tokens]
    path = "/api/auth/sessions"

    def request(i: int):
        return client.get(path, headers={"cookie": "pb_session=" + tokens[i]})

    assert not cache.exists(index)
    try:
        for n, key in enumerate(keys):
            record = dict(
                staff_id=staff + {4: 1, 6: 2, 7: 3, 8: 4, 9: 5}.get(n, 0),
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

        for resource in ("audit", "jobs"):
            assert client.get("/api/admin/" + resource).status_code == 401
            for user in (6, 7, 8, 9):
                assert admin(resource, user).status_code == 403
            for invalid in ("offset=-1", "limit=0", "limit=201", "offset=bad"):
                assert admin(resource + "?" + invalid).status_code == 422
            assert admin(resource + "?offset=99").json()["items"] == []
            assert admin(resource + "?limit=1").json()["total"] == 2
            assert admin(resource, 1).json()["items"][0]["id"] == 3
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
        logout = "/api/auth/logout"
        assert client.post(logout, headers=headers).status_code == 403
        assert client.post(logout, headers={**headers, "x-csrf-token": "invalid"}).status_code == 403
        assert request(0).status_code == 200
        signed_out = client.post(logout, headers={**headers, "x-csrf-token": "private"})
        assert signed_out.status_code == 200 and len(signed_out.headers.get_list("set-cookie")) == 2
        assert not cache.sismember(index, keys[0])
        assert request(1).status_code == 200
        assert request(0).status_code == 401
    finally:
        cache.delete(index, *keys)
        cache.close()


def probe(root: Path, db: str, redis: str, expected: int, staff: int = 0) -> None:
    env = dict(os.environ, DATABASE_URL=db, REDIS_URL=redis, PAURU_RUST_PORT="0", FRONTEND_DIR=str(root))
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
                sessions(client, redis, staff)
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
                CREATE TABLE reseller_profiles(id bigint,shop_id bigint,is_active bool,expires_at timestamptz,permissions json,parent_id bigint);
                INSERT INTO reseller_profiles VALUES(1,1,true,NULL,'["services.read","staff.manage"]',NULL),(2,1,true,now()-interval '1 day','["services.read"]',NULL),(3,2,true,NULL,'["services.read"]',NULL);
                CREATE TABLE shops(id bigint, parent_id bigint,own_mode text,title text,bot_username text);
                INSERT INTO shops VALUES (1,NULL,NULL,'Main',NULL),(2,1,'partner_panels','Child',NULL);
                CREATE TABLE audit_log(id bigint,shop_id bigint,actor_type text,actor_id bigint,action text,entity text,entity_id bigint,before json,after json,ip text,created_at timestamptz);
                INSERT INTO audit_log VALUES (1,1,'staff',42,'shop.edit','shop',1,NULL,'{}',NULL,now()),(2,1,'system',42,'job.done','=cell',1,NULL,NULL,NULL,now()),(3,2,'staff',42,'shop.edit','shop',2,NULL,NULL,NULL,now());
                CREATE TABLE jobs(id bigint,shop_id bigint,queue text,kind text,status text,attempts int,max_attempts int,run_at timestamptz,last_error text,created_at timestamptz,finished_at timestamptz,payload json,claim_token text);
                INSERT INTO jobs(id,shop_id,status,created_at) VALUES (1,1,'queued',now()),(2,1,'dead',now()),(3,2,'running',now());
                CREATE TABLE shop_settings(shop_id int,key text,value jsonb);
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
               ($1+4,1,true,1,'reseller',2),($1+5,1,true,1,'reseller',3)""",
                staff,
            )
            probe(root, dsn, redis, 200, staff)
            probe(root, dsn, "redis://127.0.0.1:1", 503)
    finally:
        await conn.execute(f"DROP SCHEMA IF EXISTS {schema} CASCADE")
        await conn.close()
    print("HTTP smoke checks passed")


if __name__ == "__main__":
    asyncio.run(main())
