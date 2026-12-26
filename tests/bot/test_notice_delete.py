from aiogram.methods import DeleteMessage, SendMessage
from aiogram.types import InlineKeyboardButton, InlineKeyboardMarkup

from paurubot.bot.callbacks import Nav
from paurubot.core import settings
from paurubot.notifications.handlers import _to_customer
from tests.bot.test_flows import UID, _customer, env  # noqa: F401
from tests.fakes.telegram import callback_update, message_update


async def test_delete_own_notice(session, env):  # type: ignore[no-untyped-def]  # noqa: F811
    shop, send, fake = env["shop"], env["send"], env["fake"]
    await send(message_update(UID, "/start"))
    customer = await _customer(session, shop.id)
    kb = InlineKeyboardMarkup(inline_keyboard=[[InlineKeyboardButton(text="Help", callback_data="help")]])
    await _to_customer(session, customer, "test", reply_markup=kb)
    assert fake.last(SendMessage).reply_markup == kb
    await settings.set_many(session, shop.id, {"record_delete_button": True})
    await session.commit()
    await _to_customer(session, customer, "test", reply_markup=kb)
    markup = fake.last(SendMessage).reply_markup
    assert len(kb.inline_keyboard) == 1
    assert markup.inline_keyboard[0] == kb.inline_keyboard[0]
    callback = markup.inline_keyboard[1][0].callback_data
    assert callback == Nav(to="dismiss_notice").pack()
    update = callback_update(UID, callback)
    await send(update)
    deleted = fake.last(DeleteMessage)
    assert (deleted.chat_id, deleted.message_id) == (UID, update.callback_query.message.message_id)
    await settings.set_many(session, shop.id, {"record_delete_button": False})
    await session.commit()
    fake.reset()
    await send(callback_update(UID, callback))
    assert not any(isinstance(c, DeleteMessage) for c in fake.calls)
