import pytest
from sqlalchemy import select

from paurubot.core import broadcast_retry, resale_broadcasts
from paurubot.db.models import Broadcast, Customer, JobStatus
from paurubot.notifications.handlers import _audience
from tests import factories


@pytest.mark.parametrize(("group", "indices"), [("unknown", [1]), ("failed", [0]), ("both", [0, 1])])
async def test_retry_snapshot(session, group, indices):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    customers = [await factories.customer(session, shop) for _ in range(5)]
    row = Broadcast(
        shop_id=shop.id,
        text="hello",
        buttons=[{"text": "site", "url": "https://example.org"}],
        status=JobStatus.DONE,
    )
    session.add(row)
    await session.flush()
    for customer, reason in zip(customers[:4], ["failed", "unknown", "blocked", "failed"], strict=True):
        await broadcast_retry.failure(session, row, customer, reason)
    customers[2].broadcast_unreachable = True
    customers[3].marketing_opt_out = True
    await session.flush()
    retry = await broadcast_retry.create_retry(session, row, None, group)
    assert retry and retry.text == row.text and retry.buttons == row.buttons
    await session.flush()
    assert await resale_broadcasts.sent_today(session, shop.id) == 1
    assert await broadcast_retry.create_retry(session, row, None, "both") is None
    assert await broadcast_retry.create_retry(session, retry, None, "both") is None
    await session.delete(row)
    await session.flush()
    stmt = select(Customer.id).where(*_audience(retry)).order_by(Customer.id)
    assert list(await session.scalars(stmt)) == [customers[i].id for i in indices]
    customers[indices[0]].marketing_opt_out = True
    await session.flush()
    assert customers[indices[0]].id not in list(await session.scalars(stmt))


async def test_worker_tracks_delivery_reasons(session, monkeypatch):  # type: ignore[no-untyped-def]
    from types import SimpleNamespace
    from unittest.mock import AsyncMock

    from paurubot.db.models.ops import BroadcastRecipient
    from paurubot.notifications import handlers, telegram

    shop = await factories.shop(session)
    recipients = [await factories.customer(session, shop) for _ in range(3)]
    source = Broadcast(shop_id=shop.id, text="test", status=JobStatus.QUEUED)
    session.add(source)
    await session.commit()
    bot = AsyncMock()
    bot.send_message.side_effect = [None, telegram.Undeliverable("blocked"), TimeoutError(), None]
    monkeypatch.setattr(telegram, "bot_for", AsyncMock(return_value=bot))
    await handlers.run_broadcast(session, SimpleNamespace(payload={"broadcast_id": source.id}))
    assert (source.sent, source.failed, source.blocked) == (1, 2, 1)
    reasons = await session.scalars(
        select(BroadcastRecipient.reason)
        .where(BroadcastRecipient.broadcast_id == source.id)
        .order_by(BroadcastRecipient.customer_id)
    )
    assert list(reasons) == ["blocked", "unknown"]
    assert recipients[1].broadcast_unreachable
    retry = await broadcast_retry.create_retry(session, source, None, "both")
    await session.commit()
    await handlers.run_broadcast(session, SimpleNamespace(payload={"broadcast_id": retry.id}))
    assert retry.sent == 1
    assert bot.send_message.await_count == 4
    assert bot.send_message.await_args.args[0] == recipients[2].telegram_id
