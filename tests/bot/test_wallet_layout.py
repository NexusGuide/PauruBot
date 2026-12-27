from aiogram.methods import SendMessage

from paurubot.bot.callbacks import Menu, Nav, Ticket
from paurubot.core import settings
from tests.bot.test_look_and_menu import UID, env  # noqa: F401
from tests.fakes.telegram import callback_update, message_update


async def test_styled_ticket_and_back(session, env):  # type: ignore[no-untyped-def]  # noqa: F811
    await settings.set_many(
        session,
        env["shop"].id,
        {"menu_mode": "inline", "account_keyboard_layout": [[{"id": "tickets", "style": "primary"}]]},
    )
    await session.commit()
    send = env["send"]
    await send(message_update(UID, "/start"))
    await send(callback_update(UID, Menu(item="wallet").pack()))
    rows = env["fake"].last(SendMessage).reply_markup.inline_keyboard
    assert rows[0][0].callback_data == Ticket(action="list").pack()
    assert rows[0][0].style == "primary"
    assert rows[1][0].callback_data == Nav(to="home").pack()
