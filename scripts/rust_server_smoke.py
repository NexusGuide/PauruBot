"""Exercise a built pauru-server against a temporary schema in a local test database."""

import asyncio
import os
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.parse import urlsplit
from uuid import uuid4

import asyncpg
import httpx
from alembic.script import ScriptDirectory

from paurubot import __version__
from paurubot.db.migrate import alembic_config


def probe(root: Path, db: str, redis: str, expected: int) -> None:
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
                CREATE TABLE shops(id int, parent_id int);
                INSERT INTO shops VALUES (1,NULL);
                CREATE TABLE shop_settings(shop_id int,key text,value jsonb);
                INSERT INTO shop_settings VALUES (1,'install_app',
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
            probe(root, dsn, redis, 200)
            probe(root, dsn, "redis://127.0.0.1:1", 503)
    finally:
        await conn.execute(f"DROP SCHEMA IF EXISTS {schema} CASCADE")
        await conn.close()
    print("HTTP smoke checks passed")


if __name__ == "__main__":
    asyncio.run(main())
