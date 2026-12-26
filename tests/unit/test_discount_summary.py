from types import SimpleNamespace

from paurubot.api.admin_common import Page
from paurubot.api.routes.admin.growth import list_codes
from paurubot.db.models import DiscountCode, DiscountRedemption, Order, OrderKind, OrderStatus
from tests import factories


async def test_discount_summary(session):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    other = await factories.shop(session, "other")
    for store in [shop, other]:
        user = await factories.customer(session, store)
        code = DiscountCode(shop_id=store.id, code="TEST")
        session.add_all([code, DiscountCode(shop_id=store.id, code="UNUSED")])
        await session.flush()
        for status in (
            OrderStatus.COMPLETED,
            OrderStatus.COMPLETED,
            OrderStatus.REFUNDED,
            OrderStatus.PENDING,
        ):
            order = Order(
                shop_id=store.id,
                customer_id=user.id,
                kind=OrderKind.PURCHASE,
                status=status,
                amount=150,
                discount_code_id=code.id,
            )
            session.add(order)
            await session.flush()
            session.add(
                DiscountRedemption(
                    shop_id=store.id, customer_id=user.id, code_id=code.id, order_id=order.id, amount=10
                )
            )
        await session.flush()
    ctx = SimpleNamespace(shop_id=shop.id, scoped=False, can=lambda p: p == "orders.read")
    result = await list_codes(ctx, session, Page(limit=1))
    assert len(result["items"]) == 1 and result["total"] == 2
    assert result["summary"] == {
        "used": 1,
        "completed": 2,
        "sales": 300,
        "average": 150,
        "savings": 20,
        "buyers": 1,
        "unused": 1,
    }
    items = (await list_codes(ctx, session, Page()))["items"]
    assert {r["code"]: r["performance"]["sales"] for r in items} == {"TEST": 300, "UNUSED": 0}
    ctx.scoped = True
    assert all("performance" not in row for row in (await list_codes(ctx, session, Page()))["items"])
    assert "summary" not in await list_codes(ctx, session, Page())
    ctx.scoped = False
    ctx.can = lambda p: False
    assert "summary" not in await list_codes(ctx, session, Page())
