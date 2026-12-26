import pytest

from paurubot.core import rebates, settings
from paurubot.db.models import Order, OrderKind, OrderStatus
from paurubot.ledger import wallet
from paurubot.ledger.accounts import wallet_balance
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


async def test_cashback(session):  # type: ignore[no-untyped-def]
    c, o = await paid(session)
    await rebates.award(session, o, settings.defaults())
    assert await wallet_balance(session, c.shop_id, c.id) == 0
    for rate in (10, 20):
        await rebates.award(session, o, {"rebate_purchase_percent": rate})
    assert await wallet_balance(session, c.shop_id, c.id) == 199
    for _ in range(2):
        await wallet.refund(session, c.shop_id, c.id, o.amount, order_id=o.id)
    assert await wallet_balance(session, c.shop_id, c.id) == 1999
    with pytest.raises(settings.SettingError):
        await settings.set_many(session, c.shop_id, {"rebate_purchase_percent": 101})


async def test_net_price(session):  # type: ignore[no-untyped-def]
    from paurubot.core.cancellation import net_paid

    _, o = await paid(session)
    assert await net_paid(session, o) == 1999
    await rebates.award(session, o, {"rebate_purchase_percent": 10})
    assert await net_paid(session, o) == 1800
