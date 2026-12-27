from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest

from paurubot.bot.posts import Post
from paurubot.bot.posts.expire import run
from paurubot.db.models import Job, JobStatus, TrustChannel
from tests import factories


async def test_expire(session):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    channel = TrustChannel(shop_id=shop.id, chat_id=-100111, title="Test")
    session.add(channel)
    await session.flush()
    bot = AsyncMock()
    bot.send_message.return_value = SimpleNamespace(message_id=501)
    ctx = Post(
        session, bot, shop.id, channel, 42, SimpleNamespace(message_id=111, reply_to_message=None), False
    )  # type: ignore[arg-type]
    with pytest.raises(ValueError):
        await run(ctx, "55 2880 DELETE")
    saved = await run(ctx, "55 20 DELETE")
    job = await session.get(Job, int(saved.split()[-1]))
    assert job.status == JobStatus.QUEUED and job.payload["mid"] == 55
    bot.delete_message.assert_not_awaited()
