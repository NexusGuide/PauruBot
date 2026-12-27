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


def test_nested_blocks():
    msg = content(
        '<h2>Title</h2><p><b>A &amp; <i>B</i></b><br><a href="https://example.com">link</a></p><ol><li>one</li><li>two</li></ol><blockquote>quote</blockquote><pre>code</pre>',
        {},
    )
    blocks = msg.model_dump()["blocks"]
    assert len(blocks) == 5 and blocks[0]["size"] == 2
    assert blocks[1]["text"][0]["text"][0] == "A & "
    assert blocks[2]["items"][1]["value"] == 2
    assert content("<b>unfinished", {}).html == "<b>unfinished"
