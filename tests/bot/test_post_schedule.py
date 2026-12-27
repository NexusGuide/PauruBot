from datetime import timedelta
from types import SimpleNamespace
from unittest.mock import AsyncMock

from paurubot.bot.posts import Post
from paurubot.bot.posts.schedule import run
from paurubot.db.base import utcnow
from paurubot.db.models import Job, JobStatus, TrustChannel
from tests import factories


async def test_schedule(session):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    channel = TrustChannel(shop_id=shop.id, chat_id=-100111, title="Test")
    session.add(channel)
    await session.flush()
    bot = AsyncMock()
    bot.send_message.return_value = SimpleNamespace(message_id=501)
    ctx = Post(
        session, bot, shop.id, channel, 42, SimpleNamespace(message_id=111, reply_to_message=None), False
    )  # type: ignore[arg-type]
    saved = await run(ctx, "10 hello")
    job = await session.get(Job, int(saved.split()[-1]))
    assert job.status == JobStatus.QUEUED and job.payload["post"]["text"] == "hello"
    assert job.run_at > utcnow() + timedelta(minutes=9)
    assert await run(ctx, "10 hello") == "Already queued."
    bot.send_message.assert_not_awaited()
