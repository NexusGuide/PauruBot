from typing import Any

from aiogram.methods import SendMessage

from paurubot.db.models import GiftCode, Service, ServiceStatus
from paurubot.ledger.accounts import wallet_balance
from tests.bot.test_flows import FA, UID, _customer, env  # noqa: F401
from tests.fakes.telegram import callback_update, message_update


async def test_confirm_link(session: Any, env: Any) -> None:  # noqa: F811
    shop, send, fake = env["shop"], env["send"], env["fake"]
    session.add(GiftCode(shop_id=shop.id, code="Bonus_20", amount=25000))
    await session.commit()
    await send(message_update(UID, "/start gift_Bonus_20"))
    customer = await _customer(session, shop.id)
    assert await wallet_balance(session, shop.id, customer.id) == 0
    confirm, cancel = [v for _, v in fake.buttons(fake.last(SendMessage))]
    await send(callback_update(UID, cancel))
    await send(callback_update(UID, confirm))
    assert await wallet_balance(session, shop.id, customer.id) == 0
    await send(message_update(UID, "/start gift_Bonus_20"))
    confirm = fake.buttons(fake.last(SendMessage))[0][1]
    await send(callback_update(UID, confirm))
    await send(callback_update(UID, confirm))
    assert await wallet_balance(session, shop.id, customer.id) == 25000


async def test_renewal_link(session: Any, env: Any) -> None:  # noqa: F811
    shop, send, fake, plan = env["shop"], env["send"], env["fake"], env["plan"]
    await send(message_update(UID, "/start"))
    customer = await _customer(session, shop.id)
    svc = Service(
        shop_id=shop.id,
        customer_id=customer.id,
        panel_id=plan.panel_id,
        plan_id=plan.id,
        panel_username="renew_me",
        status=ServiceStatus.ACTIVE,
    )
    session.add(svc)
    await session.commit()
    link = f"/start renew_{svc.id}"
    await send(message_update(UID, link))
    assert fake.last(SendMessage).text == FA("choose_renew_plan")
    await send(message_update(UID + 1, link))
    assert fake.last(SendMessage).text == FA("service_not_found")
