from datetime import timedelta
from unittest.mock import AsyncMock

from sqlalchemy import select

from paurubot.core import settings
from paurubot.db.base import utcnow
from paurubot.db.models import Job, JobStatus, OrderKind
from paurubot.notifications import telegram
from paurubot.provisioning import lifecycle
from paurubot.worker import config_files
from paurubot.worker.runner import QUEUES, Retry
from tests.unit.test_provisioning import _buy, _setup, drain, fakes, isolate_queue  # noqa: F401


async def test_config_job(session, fakes, monkeypatch):  # type: ignore[no-untyped-def]  # noqa: F811
    shop, _, plan, customer, _ = await _setup(session, fakes)
    await settings.set_many(session, shop.id, {"auto_file_delivery_enabled": True})
    order = await _buy(session, customer, OrderKind.PURCHASE, plan=plan)
    await drain(session, "provision")
    await session.refresh(order)
    stmt = select(Job).where(Job.queue == config_files.QUEUE, Job.shop_id == shop.id)
    job = (await session.scalars(stmt)).one()
    assert job.max_attempts == 10 and QUEUES[job.queue].batch == 10
    await config_files.schedule(session, order)
    await session.commit()
    assert (await session.scalars(stmt)).one().id == job.id
    bot = AsyncMock()
    monkeypatch.setattr(telegram, "bot_for", AsyncMock(return_value=bot))
    monkeypatch.setattr(lifecycle, "links", AsyncMock(return_value=["test-link"]))
    bot.send_document.side_effect = [Retry("busy", retry_after=128), Retry("network"), None]
    for attempts, delay in [(0, 128), (1, 60)]:
        start = utcnow()
        assert await drain(session, job.queue) == 1
        await session.refresh(job)
        assert job.status == JobStatus.QUEUED and job.attempts == attempts
        assert start + timedelta(seconds=delay) <= job.run_at <= utcnow() + timedelta(seconds=delay)
        job.run_at = utcnow() - timedelta(seconds=1)
        await session.commit()
    assert await drain(session, job.queue) == 1
    await session.refresh(job)
    assert job.status == JobStatus.DONE
    assert bot.send_document.await_args.args[0] == customer.telegram_id
    assert bot.send_document.await_args.args[1].data == b"test-link"


async def test_config_disabled(session, fakes):  # type: ignore[no-untyped-def]  # noqa: F811
    shop, _, plan, customer, _ = await _setup(session, fakes)
    await _buy(session, customer, OrderKind.PURCHASE, plan=plan)
    await drain(session, "provision")
    assert not await session.scalar(
        select(Job).where(Job.queue == config_files.QUEUE, Job.shop_id == shop.id)
    )
