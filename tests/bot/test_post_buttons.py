from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest

from paurubot.bot.posts import Post
from paurubot.bot.posts.buttons import run


async def test_buttons() -> None:
    bot = AsyncMock()
    ctx = Post(
        AsyncMock(), bot, 1, SimpleNamespace(chat_id=-123), 42, SimpleNamespace(reply_to_message=None), False
    )  # type: ignore[arg-type]
    with pytest.raises(ValueError):
        await run(ctx, "33")
    bot.edit_message_reply_markup.assert_not_awaited()
    await run(ctx, "33 remove")
    bot.edit_message_reply_markup.assert_awaited_once()
    assert bot.edit_message_reply_markup.await_args.kwargs["reply_markup"] is None
