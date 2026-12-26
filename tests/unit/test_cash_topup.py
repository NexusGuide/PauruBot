from paurubot.core import settings
from paurubot.ledger.accounts import wallet_balance
from paurubot.payments import voids
from tests.unit import test_provisioning
from tests.unit.test_payment_void import STAFF, _card_shop, _topup_by_card

fakes = test_provisioning.fakes


async def test_topup(session, fakes):  # type: ignore[no-untyped-def]
    shop, _, _, buyer, _ = await _card_shop(session, fakes)
    await settings.set_many(session, shop.id, {"rebate_topup_percent": 7})
    payment = await _topup_by_card(session, buyer, 100000)
    assert await wallet_balance(session, shop.id, buyer.id) == 107000
    await voids.void(session, payment.id, shop_id=shop.id, actor=STAFF, reason="duplicate")
    assert await wallet_balance(session, shop.id, buyer.id) == 0
