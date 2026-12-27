from typing import Any

import pytest

from paurubot.bot.callbacks import Admin
from paurubot.bot.routers.admin_growth import parse_ask
from paurubot.core import growth, settings
from paurubot.ledger import wallet
from paurubot.ledger.accounts import wallet_balance
from tests import factories
from tests.bot.test_look_and_menu import OWNER, env  # noqa: F401
from tests.fakes.telegram import callback_update, message_update


async def test_minimum_is_not_a_fee(session: Any) -> None:
    shop = await factories.shop(session)
    customer = await factories.customer(session, shop)
    cfg = {"wheel_enabled": True, "wheel_min_balance": 50000, "wheel_buyers_only": False}
    assert parse_ask("wheel_min_balance", "50000") == (50000, True)
    with pytest.raises(growth.GrowthError, match="wheel_balance_low"):
        await growth._check_spin(session, customer, cfg)
    await wallet.reward(session, shop.id, customer.id, 50000, key="threshold")
    await growth._check_spin(session, customer, cfg)
    assert await wallet_balance(session, shop.id, customer.id) == 50000


async def test_swap_prizes(session: Any, env: Any) -> None:  # noqa: F811
    shop, send = env["shop"], env["send"]
    await send(message_update(OWNER, "/start"))
    initial = (await settings.load(session, shop.id, fresh=True))["wheel_prizes"]
    assert len(initial) >= 2
    for action, target in (("position", 0), ("swap", 1)):
        await send(callback_update(OWNER, Admin(section="grw", action=action, id=0, page=target).pack()))
    current = (await settings.load(session, shop.id, fresh=True))["wheel_prizes"]
    assert current == [initial[1], initial[0], *initial[2:]]
