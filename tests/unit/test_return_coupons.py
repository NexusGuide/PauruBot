from datetime import timedelta

from paurubot.core.return_coupons import send_due
from paurubot.db.base import utcnow
from tests import factories


async def test_absence(session):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    c = await factories.customer(session, shop)
    assert not await send_due(session, shop.id, 12)
    c.last_seen_at = utcnow() - timedelta(days=31)
    await session.flush()
    assert await send_due(session, shop.id, 12) == 1
    assert not await send_due(session, shop.id, 12)
