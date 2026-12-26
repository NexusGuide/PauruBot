from sqlalchemy import select

from paurubot.core import settings
from paurubot.db.models import DiscountCode, Order, OrderKind, OrderStatus
from paurubot.provisioning.lifecycle import after_sale
from tests import factories


async def test_after_delivery(session):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    c = await factories.customer(session, shop)
    await settings.set_many(session, shop.id, {"next_coupon_percent": 12})
    for kind in (OrderKind.PURCHASE, OrderKind.RENEW, OrderKind.EXTRA_DAYS):
        order = Order(shop_id=shop.id, customer_id=c.id, kind=kind, status=OrderStatus.COMPLETED, amount=5000)
        session.add(order)
        await session.flush()
        await after_sale(session, order)
        await after_sale(session, order)
    assert (
        len((await session.scalars(select(DiscountCode).where(DiscountCode.customer_id == c.id))).all()) == 2
    )
