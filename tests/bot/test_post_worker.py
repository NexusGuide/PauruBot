from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest

from paurubot.db.models import TrustChannel
from paurubot.worker import channel_posts
from paurubot.worker.queue import Claimed
from paurubot.worker.runner import Permanent
from tests import factories


async def test_check_again(session, monkeypatch):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    channel = TrustChannel(shop_id=shop.id, chat_id=-100111, title="Test")
    session.add(channel)
    await session.flush()
    job = Claimed(
        1,
        "publish",
        {
            "channel": channel.id,
            "chat": channel.chat_id,
            "user": 44,
            "post": {"media": "text", "text": "test", "buttons": []},
        },
        1,
        1,
        shop.id,
        "claim",
    )
    bot = AsyncMock()
    bot.send_message.return_value = SimpleNamespace(message_id=4)
    monkeypatch.setattr(channel_posts, "bot_for", AsyncMock(return_value=bot))
    monkeypatch.setattr(
        channel_posts,
        "resolve_staff",
        AsyncMock(return_value=SimpleNamespace(can=lambda permission: True, id=1)),
    )
    rights = AsyncMock(side_effect=PermissionError)
    monkeypatch.setattr(channel_posts, "check_access", rights)
    with pytest.raises(Permanent):
        await channel_posts.deliver(session, job)
    bot.send_message.assert_not_awaited()
    rights.side_effect = None
    await channel_posts.deliver(session, job)
    bot.send_message.assert_awaited_once()
    job.kind = "expire"
    job.payload["mid"] = 4
    await channel_posts.deliver(session, job)
    bot.delete_message.assert_awaited_once_with(-100111, 4)
    channel.is_active = False
    await session.flush()
    with pytest.raises(Permanent):
        await channel_posts.deliver(session, job)
