from paurubot.core import sale_gifts
from paurubot.db.models import Order, OrderKind, OrderStatus
from paurubot.ledger import wallet
from tests import factories


async def paid(db, kind=OrderKind.PURCHASE, c=None):  # type: ignore[no-untyped-def]
    if c is None:
        c = await factories.customer(db, await factories.shop(db))
    o = Order(shop_id=c.shop_id, customer_id=c.id, kind=kind, status=OrderStatus.COMPLETED, amount=1999)
    db.add(o)
    await db.flush()
    await wallet.reward(db, c.shop_id, c.id, o.amount, key=f"seed:{o.id}")
    await wallet.charge(db, c.shop_id, c.id, o.amount, order_id=o.id)
    return c, o


async def test_issue(session):  # type: ignore[no-untyped-def]
    c, o = await paid(session)
    await sale_gifts.issue(session, o, c, {"sale_gift_gb": 3})
    assert sale_gifts.available(o)
    o.status = OrderStatus.REFUNDED
    assert not sale_gifts.available(o)
