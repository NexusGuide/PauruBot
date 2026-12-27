from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest

from paurubot.bot.posts import Post
from paurubot.bot.posts.send import run


async def test_send() -> None:
    bot = AsyncMock()
    ctx = Post(
        AsyncMock(), bot, 1, SimpleNamespace(chat_id=-123), 42, SimpleNamespace(reply_to_message=None), False
    )  # type: ignore[arg-type]
    with pytest.raises(ValueError):
        await run(ctx, "")
    bot.send_message.assert_not_awaited()
    await run(ctx, "hello\n+ go | https://example.org")
    bot.send_message.assert_awaited_once()
    assert bot.send_message.await_args.kwargs["reply_markup"].inline_keyboard[0][0].text == "go"
