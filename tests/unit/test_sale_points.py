from paurubot.core.sale_points import award, reverse
from paurubot.db.models import Order, OrderKind, OrderStatus
from tests import factories


async def test_reversal(session):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    c = await factories.customer(session, shop)
    order = Order(
        shop_id=shop.id, customer_id=c.id, kind=OrderKind.PURCHASE, amount=3499, status=OrderStatus.COMPLETED
    )
    session.add(order)
    await session.flush()
    await award(session, order, 1000)
    await award(session, order, 1000)
    assert c.club_points == 3
    order.status = OrderStatus.REFUNDED
    await reverse(session, order)
    await reverse(session, order)
    assert c.club_points == 0
