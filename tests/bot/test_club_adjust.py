from paurubot.core import customers
from tests.bot.test_look_and_menu import OWNER, UID, env  # noqa: F401
from tests.fakes.telegram import message_update


async def test_adjust(session, env):  # type: ignore[no-untyped-def]  # noqa: F811
    for user in (UID, OWNER):
        await env["send"](message_update(user, "/start"))
        await env["send"](message_update(user, f"/adjustpoints {UID} +12 gift"))
    c = await customers.by_telegram(session, env["shop"].id, UID)
    assert c and c.club_points == 12
