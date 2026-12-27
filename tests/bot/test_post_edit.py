from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest

from paurubot.bot.posts import Post
from paurubot.bot.posts.edit import run


async def test_edit() -> None:
    bot = AsyncMock()
    ctx = Post(
        AsyncMock(), bot, 1, SimpleNamespace(chat_id=-123), 42, SimpleNamespace(reply_to_message=None), False
    )  # type: ignore[arg-type]
    with pytest.raises(ValueError):
        await run(ctx, "33 text")
    bot.edit_message_caption.assert_not_awaited()
    await run(ctx, "33 caption hi")
    bot.edit_message_caption.assert_awaited_once()
    assert bot.edit_message_caption.await_args.kwargs["caption"] == "hi"
