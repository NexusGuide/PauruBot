from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest

from paurubot.bot.posts import Post
from paurubot.bot.posts.delete import run


async def test_delete() -> None:
    bot = AsyncMock()
    ctx = Post(
        AsyncMock(), bot, 1, SimpleNamespace(chat_id=-123), 42, SimpleNamespace(reply_to_message=None), False
    )  # type: ignore[arg-type]
    with pytest.raises(ValueError):
        await run(ctx, "33")
    bot.delete_message.assert_not_awaited()
    await run(ctx, "33 DELETE")
    bot.delete_message.assert_awaited_once()
    assert bot.delete_message.await_args.kwargs["message_id"] == 33
