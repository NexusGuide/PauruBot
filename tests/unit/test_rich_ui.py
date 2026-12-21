from unittest.mock import AsyncMock

from aiogram import Bot
from aiogram.exceptions import TelegramBadRequest
from aiogram.methods import SendMessage
from aiogram.types import Message

from paurubot.bot.rich_ui import content, preference, render


async def test_opt_in(monkeypatch):  # type: ignore[no-untyped-def]
    bot = Bot("42:fake")
    msg = Message.model_validate(
        dict(message_id=1, date=1, chat=dict(id=9, type="private"), text="hello")
    ).as_(bot)
    send = AsyncMock()
    monkeypatch.setattr(bot, "send_rich_message", send)
    marked = AsyncMock(return_value={})
    monkeypatch.setattr("paurubot.kv.marked", marked)
    assert not await render(msg, False, "hi", None, {})
    send.assert_not_called()
    marked.return_value = {preference(42, 9): "1"}
    assert await render(msg, False, "سلام", None, {})
    assert content("سلام", {}).is_rtl
    send.side_effect = TelegramBadRequest(method=SendMessage(chat_id=9, text="x"), message="unsupported")
    assert not await render(msg, False, "hi", None, {})
