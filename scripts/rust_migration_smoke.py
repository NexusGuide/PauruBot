"""Cross-check Rust upgrades against Alembic in disposable local PostgreSQL schemas."""

import asyncio
import json
import os
import sys
from urllib.parse import urlsplit
from uuid import uuid4

from sqlalchemy import text
from sqlalchemy.ext.asyncio import create_async_engine

from paurubot.db.migrate import _upgrade

SEED = [
    "INSERT INTO shops(title,currency,default_locale,status,updated_at,created_at) VALUES('shop','IRT','fa','active',now(),now())",
    "INSERT INTO customers(shop_id,telegram_id,is_banned,referral_rewarded,tags,created_at) VALUES(1,111,false,false,'[]',now())",
    """INSERT INTO panels(shop_id,name,kind,base_url,username,password_enc,options,allow_private_address,username_method,username_prefix,username_sequence,is_active,updated_at,created_at)
VALUES(1,'local','marzban','https://example.invalid','local','test','{}',false,'random','',1,true,now(),now())""",
    """INSERT INTO services(shop_id,customer_id,panel_id,panel_username,panel_data,status,is_trial,data_limit,used_bytes,alerts_sent,updated_at,created_at)
SELECT 1,1,1,'user'||i,'{}','active',false,1000,i,'{}',now(),now() FROM generate_series(1,1001)i""",
]


async def snapshot(conn):
    parts = []
    for sql in [
        "SELECT table_name,column_name,data_type,is_nullable,column_default,character_maximum_length FROM information_schema.columns WHERE table_schema=current_schema()",
        "SELECT tablename,indexname,indexdef FROM pg_indexes WHERE schemaname=current_schema()",
        "SELECT conname,pg_get_constraintdef(oid) FROM pg_constraint WHERE connamespace=current_schema()::regnamespace",
        "SELECT tgname,pg_get_triggerdef(t.oid) FROM pg_trigger t JOIN pg_class c ON c.oid=t.tgrelid WHERE c.relnamespace=current_schema()::regnamespace AND NOT tgisinternal",
        "SELECT proname,prosrc FROM pg_proc WHERE pronamespace=current_schema()::regnamespace",
        "SELECT version_num FROM alembic_version",
    ]:
        schema = await conn.scalar(text("select current_schema()"))
        parts.extend(str(tuple(row)).replace(schema, "test_schema") for row in await conn.execute(text(sql)))
    return sorted(parts)


async def main():
    url = os.environ["DATABASE_URL"].replace("postgresql+asyncpg://", "postgresql://")
    check = urlsplit(url)
    if check.hostname not in ("localhost", "127.0.0.1") or check.query or not check.path.endswith("_test"):
        raise ValueError("use local disposable test database")
    engine = create_async_engine(url.replace("postgresql://", "postgresql+asyncpg://"))
    async with engine.connect() as conn:
        for version in ("head", None, "0003"):
            schema = "upgrade_" + uuid4().hex
            await conn.execute(text(f"CREATE SCHEMA {schema}"))
            await conn.execute(text(f"SET search_path TO {schema}"))
            await conn.commit()

            role = "runtime_" + uuid4().hex

            async def migrate(ok=True, schema=schema, split=False, role=role):
                owner = url + "?options=-csearch_path%3D" + schema
                runtime = (
                    "postgresql://"
                    + role
                    + ":"
                    + uuid4().hex
                    + "%27%2B%26@"
                    + owner.rsplit("@", 1)[-1].removeprefix("postgresql://")
                )
                proc = await asyncio.create_subprocess_exec(
                    sys.argv[1],
                    "migrate",
                    env=dict(
                        os.environ,
                        DATABASE_URL=runtime if split else owner,
                        DATABASE_OWNER_URL=owner if split else "",
                        ENVIRONMENT="test",
                    ),
                    stdout=asyncio.subprocess.PIPE,
                    stderr=asyncio.subprocess.PIPE,
                )
                out, err = await asyncio.wait_for(proc.communicate(), 120)
                assert (proc.returncode == 0) == ok, err
                return json.loads(out) if ok else None

            try:
                if version:
                    await conn.run_sync(_upgrade, version)
                    if version == "0003":
                        for sql in SEED:
                            await conn.execute(text(sql))
                    await conn.commit()
                if version == "head":
                    expected = await snapshot(conn)
                    assert (await migrate())["applied"] == 0
                    if await conn.scalar(
                        text("SELECT rolsuper OR rolcreaterole FROM pg_roles WHERE rolname=current_user")
                    ):
                        assert (await migrate(split=True))["applied"] == 0
                        assert (await migrate(split=True))["applied"] == 0
                        await conn.execute(text("CREATE TABLE new_data(id bigserial)"))
                        rights = (
                            await conn.execute(
                                text("""
                            SELECT has_table_privilege(:role,'alembic_version','SELECT'),
                            has_table_privilege(:role,'alembic_version','INSERT,UPDATE,DELETE,TRUNCATE'),
                            has_schema_privilege(:role,current_schema(),'CREATE'),
                            has_table_privilege(:role,'customers','INSERT'),
                            has_table_privilege(:role,'customers','TRUNCATE'),
                            has_table_privilege(:role,'new_data','UPDATE'),
                            has_sequence_privilege(:role,'new_data_id_seq','USAGE')
                        """),
                                {"role": role},
                            )
                        ).one()
                        assert tuple(rights) == (True, False, False, True, False, True, True)
                else:
                    assert (await migrate())["applied"] > 0
                    actual = await snapshot(conn)
                    assert expected == actual, list(set(actual) ^ set(expected))[:5]
                    if version:
                        counts = (
                            await conn.execute(
                                text(
                                    "SELECT count(distinct sub_token),min(length(sub_token)),sum(used_bytes) FROM services"
                                )
                            )
                        ).one()
                        assert tuple(counts) == (1001, 32, 501501)
                    await conn.commit()
                    assert (await migrate())["applied"] == 0
                    await conn.execute(text("UPDATE alembic_version SET version_num='future_test'"))
                    await conn.commit()
                    await migrate(False)
                    assert await conn.scalar(text("SELECT version_num FROM alembic_version")) == "future_test"
            finally:
                await conn.rollback()
                await conn.execute(text(f"DROP SCHEMA {schema} CASCADE"))
                if await conn.scalar(text("SELECT 1 FROM pg_roles WHERE rolname=:role"), {"role": role}):
                    db = await conn.scalar(text("SELECT quote_ident(current_database())"))
                    await conn.execute(text(f"REVOKE CONNECT ON DATABASE {db} FROM {role}"))
                    await conn.execute(text(f"DROP ROLE {role}"))
                await conn.commit()
    await engine.dispose()
    print("Rust schema, legacy service backfill, replay and future-version refusal verified")


if __name__ == "__main__":
    asyncio.run(main())
