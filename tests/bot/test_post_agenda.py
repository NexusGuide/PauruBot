from types import SimpleNamespace
from unittest.mock import AsyncMock

from paurubot.bot.posts import Post
from paurubot.bot.posts.agenda import run
from paurubot.db.models import Job, TrustChannel
from tests import factories


async def test_agenda(session):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    channel = TrustChannel(shop_id=shop.id, chat_id=-100111, title="Test")
    session.add(channel)
    await session.flush()
    bot = AsyncMock()
    bot.send_message.return_value = SimpleNamespace(message_id=501)
    ctx = Post(
        session, bot, shop.id, channel, 42, SimpleNamespace(message_id=111, reply_to_message=None), False
    )  # type: ignore[arg-type]
    job = Job(
        shop_id=shop.id,
        queue="channel_posts",
        kind="publish",
        payload={"channel": channel.id, "chat": channel.chat_id, "user": 42, "post": {"text": "hi"}},
    )
    session.add(job)
    await session.flush()
    assert "hi" in await run(ctx, "list")
    ctx.user = 77
    assert "Not in" in await run(ctx, "cancel " + str(job.id))
    ctx.user = 42
    assert "canceled" in await run(ctx, "cancel " + str(job.id))
    assert await run(ctx, "list") == "No queued operations."
