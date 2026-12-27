from datetime import timedelta
from unittest.mock import AsyncMock

from paurubot.bot.reservations import pending
from paurubot.core import orders
from paurubot.db.base import utcnow
from paurubot.db.models import Order, OrderKind, OrderStatus, Service
from tests import factories


async def sample(db, monkeypatch):  # type: ignore[no-untyped-def]
    shop = await factories.shop(db)
    c = await factories.customer(db, shop)
    p = await factories.panel(db, shop)
    s = Service(shop_id=shop.id, customer_id=c.id, panel_id=p.id, panel_username="later")
    db.add(s)
    await db.flush()
    o = Order(
        shop_id=shop.id,
        customer_id=c.id,
        service_id=s.id,
        amount=150,
        kind=OrderKind.RENEW,
        status=OrderStatus.PAID,
        params={"fixed_start": True, "queued_start_at": (utcnow() + timedelta(days=2)).isoformat()},
    )
    db.add(o)
    await db.flush()
    monkeypatch.setattr(orders.shop_settings, "get", AsyncMock(return_value=True))
    await orders.enqueue_provision(db, o)
    await db.flush()
    return c, o


async def test_scope(session, monkeypatch):  # type: ignore[no-untyped-def]
    c, o = await sample(session, monkeypatch)
    assert await session.scalar(pending(c.shop_id, c.id)) == o.id
    assert await session.scalar(pending(c.shop_id, c.id + 1)) is None
    assert await session.scalar(pending(c.shop_id + 1)) is None
    o.status = OrderStatus.COMPLETED
    await session.flush()
    assert await session.scalar(pending(c.shop_id)) is None
