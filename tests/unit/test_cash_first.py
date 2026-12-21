from paurubot.core import rebates
from paurubot.ledger.accounts import wallet_balance
from tests.unit.test_rebates import paid


async def test_first(session):  # type: ignore[no-untyped-def]
    c, first = await paid(session)
    _, second = await paid(session, c=c)
    cfg = {"rebate_first_only": True, "rebate_purchase_percent": 10}
    await rebates.award(session, second, cfg)
    assert await wallet_balance(session, c.shop_id, c.id) == 0
    await rebates.award(session, first, cfg)
    assert await wallet_balance(session, c.shop_id, c.id) == 199
