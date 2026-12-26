from sqlalchemy import select

from paurubot.core import settings
from paurubot.db.base import utcnow
from paurubot.db.models import DiscountCode, Order, OrderKind, OrderStatus
from paurubot.provisioning.rewards import reward_referrer
from tests import factories


async def test_inviter(session):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    c = await factories.customer(session, shop)
    a = await factories.customer(session, shop)
    c.referrer_id = a.id
    await settings.set_many(
        session, shop.id, {"inviter_coupon_percent": 12, "referral_percent": 0, "referral_enabled": True}
    )
    for _ in range(2):
        order = Order(
            shop_id=shop.id,
            customer_id=c.id,
            kind=OrderKind.PURCHASE,
            status=OrderStatus.COMPLETED,
            completed_at=utcnow(),
            amount=50000,
        )
        session.add(order)
        await session.flush()
        await reward_referrer(session, order)
    assert (
        await session.scalars(select(DiscountCode.customer_id).where(DiscountCode.shop_id == shop.id))
    ).all() == [a.id]
