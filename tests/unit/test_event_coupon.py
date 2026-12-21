from sqlalchemy import select

from paurubot.core.event_coupon import issue
from paurubot.db.models import DiscountCode
from tests import factories


async def test_coupon_event(session):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    c = await factories.customer(session, shop)
    assert not await issue(session, c, 0, "e")
    assert await issue(session, c, 12, "e")
    assert not await issue(session, c, 12, "e")
    row = (await session.scalars(select(DiscountCode).where(DiscountCode.customer_id == c.id))).one()
    assert row.max_uses == 1 and row.value == 12 and row.expires_at
    c.marketing_opt_out = True
    await session.flush()
    assert not await issue(session, c, 12, "e2")
