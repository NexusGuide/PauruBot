from paurubot.core.rebate_report import report
from paurubot.core.rebates import award
from paurubot.db.base import utcnow
from paurubot.ledger import wallet
from tests.unit.test_rebates import paid


async def test_report(session):  # type: ignore[no-untyped-def]
    c, o = await paid(session)
    await award(session, o, {"rebate_purchase_percent": 10})
    await wallet.refund(session, c.shop_id, c.id, o.amount, order_id=o.id)
    start = utcnow().replace(day=1, hour=0, minute=0, second=0, microsecond=0)
    result = await report(session, c.shop_id, start)
    assert result["order:cashback"] == (1, 199)
    assert result["order:cashback:reverse"] == (1, -199)
    assert (await report(session, c.shop_id + 1, start))["order:cashback"] == (0, 0)
