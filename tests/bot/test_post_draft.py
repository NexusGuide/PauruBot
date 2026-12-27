from types import SimpleNamespace
from unittest.mock import AsyncMock

from paurubot.bot.posts import Post
from paurubot.bot.posts.draft import run
from paurubot.db.models import TrustChannel
from tests import factories


async def test_draft(session):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    channel = TrustChannel(shop_id=shop.id, chat_id=-100111, title="Test")
    session.add(channel)
    await session.flush()
    bot = AsyncMock()
    bot.send_message.return_value = SimpleNamespace(message_id=501)
    ctx = Post(
        session, bot, shop.id, channel, 42, SimpleNamespace(message_id=111, reply_to_message=None), False
    )  # type: ignore[arg-type]
    saved = await run(ctx, "save hello")
    mid = saved.split()[-1]
    assert "hello" in await run(ctx, "list")
    await run(ctx, "preview " + mid)
    assert bot.send_message.await_args.args[0] == 42
    await run(ctx, "publish " + mid)
    assert bot.send_message.await_args.args[0] == -100111
    await session.flush()
    assert await run(ctx, "list") == "No drafts."
