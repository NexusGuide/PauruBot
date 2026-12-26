from unittest.mock import AsyncMock, MagicMock

from paurubot.bot.rich_ui import render


async def test_edit(monkeypatch):  # type: ignore[no-untyped-def]
    monkeypatch.setattr("paurubot.bot.rich_ui.enabled", AsyncMock(return_value=True))
    m = MagicMock()
    m.bot.edit_message_text = AsyncMock()
    await render(m, True, "hello", None, {})
    assert m.bot.edit_message_text.await_args.kwargs["message_id"] == m.message_id
    assert m.bot.edit_message_text.await_args.kwargs["reply_markup"] is None
    m.bot.send_rich_message.assert_not_called()
