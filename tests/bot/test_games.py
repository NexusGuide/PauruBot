from types import SimpleNamespace
from typing import Any

import pytest
from aiogram.methods import SendMessage
from aiogram.types import Message

from paurubot.bot.routers.growth import Fun
from paurubot.core import growth, settings
from paurubot.ledger.accounts import wallet_balance
from tests.bot.test_flows import FA, UID, _customer, env  # noqa: F401
from tests.fakes.telegram import callback_update, message_update


@pytest.mark.parametrize(
    ("game", "wins", "maximum"),
    [
        ("dice", [6], 6),
        ("darts", [6], 6),
        ("bowling", [6], 6),
        ("basketball", [4, 5], 5),
        ("football", [3, 4, 5], 5),
    ],
)
def test_scores(game: str, wins: list[int], maximum: int) -> None:
    assert [n for n in range(1, maximum + 1) if growth.dice_wins(game, n)] == wins


def test_hands() -> None:
    for n in range(3):
        assert growth.hand_result(n, n) == 0
        assert growth.hand_result((n + 1) % 3, n) == 1
        assert growth.hand_result(n, (n + 1) % 3) == 2


async def test_game_menu_and_cooldown(session: Any, env: Any, monkeypatch: Any) -> None:  # noqa: F811
    shop, send, fake = env["shop"], env["send"], env["fake"]
    await send(message_update(UID, "/start"))
    await send(message_update(UID, "/games"))
    assert fake.last(SendMessage).text == FA("wheel_off")
    await settings.set_many(
        session,
        shop.id,
        {
            "wheel_games_enabled": True,
            "wheel_enabled": True,
            "wheel_games_prize": 2500,
            "wheel_buyers_only": False,
        },
    )
    await session.commit()
    await send(message_update(UID, "/games"))
    assert len(fake.buttons(fake.last(SendMessage))) == 6
    await send(callback_update(UID, Fun(action="play_rps").pack()))
    await send(callback_update(UID, Fun(action="play_rps", id=1).pack()))
    customer = await _customer(session, shop.id)
    first = await growth.last_spin(session, customer)
    assert first
    await send(message_update(UID, "/dice"))
    assert (await growth.last_spin(session, customer)).id == first.id
    assert FA("games_wait", hours=24, minutes=0) in fake.last(SendMessage).text

    async def six(*args: Any, **kwargs: Any) -> Any:
        assert kwargs["emoji"] == "🎲"
        return SimpleNamespace(dice=SimpleNamespace(value=6))

    monkeypatch.setattr(Message, "answer_dice", six)
    monkeypatch.setattr("paurubot.bot.routers.growth.DICE_ANIMATION", 0)
    await send(message_update(UID + 1, "/start"))
    await send(message_update(UID + 1, "/dice"))
    winner = await _customer(session, shop.id, UID + 1)
    assert await wallet_balance(session, shop.id, winner.id) == 2500
    await send(callback_update(UID + 1, Fun(action="play_darts").pack()))
    assert await wallet_balance(session, shop.id, winner.id) == 2500
