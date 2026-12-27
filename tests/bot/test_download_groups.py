from typing import Any

import pytest
from aiogram.methods import AnswerCallbackQuery, SendMessage

from paurubot.core import apps, settings
from tests.bot.test_look_and_menu import FA, UID, env  # noqa: F401
from tests.fakes.telegram import callback_update, message_update

ITEMS = [
    {
        "group": "client",
        "target": target,
        "name": "Client",
        "platform": "android",
        "store_url": f"https://example.org/{target}",
    }
    for target in ["arm64", "x86"]
]


def test_download_selection() -> None:
    items = apps.validate(ITEMS)
    assert apps.select_download(items, "client") == items
    assert apps.select_download(items, "client_x86") == [items[1]]
    assert not apps.select_download(items, "client_")
    assert not apps.select_download(items, "unknown")
    with pytest.raises(apps.AppError):
        apps.validate([{**ITEMS[0], "target": "bad/target"}])


async def test_grouped_links(session: Any, env: Any) -> None:  # noqa: F811
    send, fake = env["send"], env["fake"]
    await settings.set_many(session, env["shop"].id, {"download_apps": ITEMS})
    await session.commit()
    await send(message_update(UID, "/start app_client"))
    sent = [msg for msg in fake.calls if isinstance(msg, SendMessage) and "Client" in msg.text]
    assert len(sent) == 2
    await send(callback_update(UID, "apps:client"))
    assert fake.last(AnswerCallbackQuery).text == FA("app_processing")
    fake.reset()
    await send(message_update(UID, "/start app_client_x86"))
    assert "x86" in fake.last(SendMessage).text
    assert not any("arm64" in text for text in fake.texts())
    await send(message_update(UID, "/apps"))
    assert any(value == "apps:client_arm64" for _, value in fake.buttons(fake.last(SendMessage)))
