from paurubot.core import rebates
from paurubot.ledger import wallet
from tests.unit.test_rebates import paid


async def test_history(session):  # type: ignore[no-untyped-def]
    c, o = await paid(session)
    other, _ = await paid(session)
    await rebates.award(session, o, {"rebate_purchase_percent": 10})
    await wallet.refund(session, c.shop_id, c.id, o.amount, order_id=o.id)
    rows = await rebates.history(session, c)
    assert [n for _, n, _ in rows] == [-199, 199]
    assert len(await rebates.history(session, c, rows[0][0])) == 1
    assert not await rebates.history(session, other)
