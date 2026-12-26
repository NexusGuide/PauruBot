from paurubot.core import rebates, settings
from paurubot.db.models import OrderKind
from paurubot.ledger.accounts import wallet_balance
from tests.unit.test_rebates import paid


async def test_extra_volume(session):  # type: ignore[no-untyped-def]
    c, o = await paid(session, OrderKind.EXTRA_VOLUME)
    cfg = settings.defaults()
    assert cfg["rebate_extra_volume_percent"] == 0
    cfg["rebate_purchase_percent"] = 25
    await rebates.award(session, o, cfg)
    assert await wallet_balance(session, c.shop_id, c.id) == 0
    cfg["rebate_extra_volume_percent"] = settings.coerce("rebate_extra_volume_percent", 5)
    await rebates.award(session, o, cfg)
    assert await wallet_balance(session, c.shop_id, c.id) == 99
