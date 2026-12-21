from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from aiogram.methods import SendMessage

from paurubot.bot.posts import check_access, split_buttons
from paurubot.db.models import TrustChannel
from tests.bot.test_look_and_menu import OWNER, UID, env  # noqa: F401
from tests.fakes.telegram import message_update


async def test_help(session, env):  # type: ignore[no-untyped-def]  # noqa: F811
    session.add(TrustChannel(shop_id=env["shop"].id, chat_id=-1001, title="TestNews"))
    await session.commit()
    for uid in [UID, OWNER]:
        await env["send"](message_update(uid, "/start"))
        env["fake"].reset()
        await env["send"](message_update(uid, "/post"))
        assert any(isinstance(c, SendMessage) and "TestNews" in c.text for c in env["fake"].calls) == (
            uid == OWNER
        )


async def test_rights() -> None:
    bot = SimpleNamespace(
        id=1,
        get_chat=AsyncMock(return_value=SimpleNamespace(type="channel")),
        get_chat_member=AsyncMock(
            side_effect=[SimpleNamespace(status="creator"), SimpleNamespace(status="member")]
        ),
    )
    with pytest.raises(PermissionError):
        await check_access(bot, -123, 42, "can_post_messages")


def test_parse() -> None:
    assert split_buttons("hi\n+ go | https://example.org") == ("hi", [("go", "https://example.org")])
    with pytest.raises(ValueError):
        split_buttons("+ bad | invalid")
