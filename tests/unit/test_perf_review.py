from datetime import timedelta

from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core import child_features, customers
from paurubot.db.base import utcnow
from paurubot.db.models import Job, JobStatus
from paurubot.worker.queue import ready_queues
from tests import factories


async def test_returning_customer_keeps_identity_and_referral(session: AsyncSession) -> None:
    shop = await factories.shop(session)
    parent = await factories.customer(session, shop)
    first, created = await customers.upsert_from_telegram(
        session, shop.id, 345, username="old", first_name="Old", locale="fa"
    )
    assert created
    first.referrer_id = parent.id
    first.blocked_bot_at = utcnow()
    await session.flush()
    again, created = await customers.upsert_from_telegram(
        session, shop.id, 345, username=None, first_name="New", locale="en"
    )
    assert not created and again is first and again.first_name == "New"
    assert again.username is None and again.locale == "fa" and again.blocked_bot_at is None
    assert again.reseller_profile is None
    assert await customers.referral_count(session, parent.id) == 1


async def test_feature_precedence(session: AsyncSession) -> None:
    parent = await factories.shop(session)
    child = await factories.shop(session)
    child.parent_id = parent.id
    await child_features.save_defaults(session, parent.id, {"forced_join": False})
    assert not (await child_features.effective_for_shop(session, child))["forced_join"]
    await child_features.save_overrides(session, child.id, {"forced_join": True})
    assert (await child_features.effective_for_shop(session, child))["forced_join"]


async def test_idle_probe_skips_future_jobs_and_recovers_expired_leases(session: AsyncSession) -> None:
    now = utcnow()
    names = ("ready", "later", "expired", "busy", "done")
    for name, status in zip(
        names,
        (JobStatus.QUEUED, JobStatus.QUEUED, JobStatus.RUNNING, JobStatus.RUNNING, JobStatus.DONE),
        strict=True,
    ):
        session.add(
            Job(
                queue=name,
                kind="probe",
                payload={},
                status=status,
                run_at=now + timedelta(minutes=1 if name == "later" else -1),
                lease_until=now + timedelta(minutes=1 if name == "busy" else -1),
            )
        )
    await session.flush()
    assert await ready_queues(session, names) == {"ready", "expired"}
    assert await ready_queues(session, ()) == set()


def test_cache_caps_tenants_without_extending_ttl(monkeypatch) -> None:  # type: ignore[no-untyped-def]
    from paurubot.core import shop_cache

    now = 1.0
    monkeypatch.setattr(shop_cache.time, "monotonic", lambda: now)
    cache = shop_cache.ShopCache[str](ttl=15, limit=2)
    cache.put(1, "one")
    cache.put(2, "two")
    now = 10.0
    assert cache.get(1) == "one"
    cache.put(3, "three")
    assert cache.get(2) is None
    now = 16.0
    assert cache.get(1) is None and cache.get(3) == "three"
    cache.invalidate()
    assert cache.get(3) is None


async def test_timed_text_does_not_overwrite_cached_translation(session: AsyncSession) -> None:
    from paurubot import i18n
    from paurubot.db.models import BotText
    from paurubot.db.models.foxima import TemporaryBotText

    shop = await factories.shop(session)
    i18n.invalidate(shop.id)
    timed = TemporaryBotText(
        shop_id=shop.id,
        lang="fa",
        text_key="start",
        temporary_value="sale",
        expires_at=utcnow() + timedelta(minutes=2),
    )
    session.add_all([timed, BotText(shop_id=shop.id, locale="fa", key="start", value="original")])
    await session.flush()
    try:
        assert (await i18n.texts_for(session, shop.id, "fa")).raw("start") == "sale"
        timed.expires_at = utcnow() - timedelta(seconds=1)
        await session.flush()
        assert (await i18n.texts_for(session, shop.id, "fa")).raw("start") == "original"
    finally:
        i18n.invalidate(shop.id)
