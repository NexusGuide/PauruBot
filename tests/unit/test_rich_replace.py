from unittest.mock import AsyncMock, MagicMock

from paurubot.bot.rich_ui import render


async def test_replace(monkeypatch):  # type: ignore[no-untyped-def]
    monkeypatch.setattr("paurubot.bot.rich_ui.enabled", AsyncMock(return_value=True))
    mark = AsyncMock()
    monkeypatch.setattr("paurubot.kv.mark", mark)
    m = MagicMock(text=None, rich_message=None, message_id=3)
    m.bot.id = 4
    m.chat.id = 5
    m.bot.send_rich_message = AsyncMock(return_value=MagicMock(message_id=6))
    m.bot.edit_message_reply_markup = AsyncMock()
    assert await render(m, True, "hello", None, {})
    mark.assert_awaited_once_with("replacement:4:5:3", ttl=86400, value="6")
    m.bot.edit_message_reply_markup.assert_awaited_once()
