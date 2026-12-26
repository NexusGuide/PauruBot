from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from aiogram.exceptions import TelegramBadRequest
from aiogram.methods import SendPhoto

from paurubot import kv
from paurubot.bot.callbacks import Admin, Menu, Wallet
from paurubot.bot.routers import foxima
from paurubot.core import settings
from paurubot.foxima import ux
from paurubot.foxima.ux import upsert_section_media
from tests.bot.test_look_and_menu import OWNER, UID, env  # noqa: F401
from tests.fakes.telegram import callback_update, message_update


async def test_entry(session, env):  # type: ignore[no-untyped-def]  # noqa: F811
    await settings.set_many(session, env["shop"].id, {"menu_mode": "inline"})
    await upsert_section_media(
        session, shop_id=env["shop"].id, section_id="wallet", media_type="photo", file_id="pic"
    )
    await session.commit()
    await env["send"](message_update(UID, "/start"))
    for count in (1, 2):
        await env["send"](callback_update(UID, Menu(item="wallet").pack()))
        await env["send"](callback_update(UID, Wallet(action="home").pack()))
        assert sum(isinstance(c, SendPhoto) for c in env["fake"].calls) == count


@pytest.mark.parametrize("prev", [10, 11, 12, None])
async def test_cleanup(monkeypatch, prev):  # type: ignore[no-untyped-def]
    session = SimpleNamespace(info={"clean_section_banners": True})
    message = SimpleNamespace(
        bot=SimpleNamespace(id=1, delete_message=AsyncMock()),
        chat=SimpleNamespace(id=2, type="private"),
        message_id=11,
        answer_photo=AsyncMock(return_value=SimpleNamespace(message_id=12)),
    )
    monkeypatch.setattr(
        foxima.fx_ux,
        "get_section_media",
        AsyncMock(return_value=SimpleNamespace(media_type="photo", file_id="test", caption="")),
    )
    key = "decor:3:1:2:wallet"
    monkeypatch.setattr(kv, "marked", AsyncMock(return_value={key: str(prev)}))
    mark = AsyncMock()
    monkeypatch.setattr(kv, "mark", mark)
    if prev is None:
        message.answer_photo.side_effect = TelegramBadRequest(
            method=SendPhoto(chat_id=2, photo="test"), message="expired"
        )
    for _ in range(2):
        assert await foxima.send_section_banner(message, session, shop_id=3, section_id="wallet") is (
            prev is not None
        )
    message.answer_photo.assert_awaited_once()
    if prev == 10:
        message.bot.delete_message.assert_awaited_once_with(2, 10)
    else:
        message.bot.delete_message.assert_not_awaited()
    if prev is None:
        mark.assert_not_awaited()
    else:
        mark.assert_awaited_once_with(key, 172800, "12")


async def test_section_preview(session, env) -> None:  # type: ignore[no-untyped-def]  # noqa: F811
    send, fake = env["send"], env["fake"]
    await send(message_update(OWNER, "/start"))
    await ux.upsert_section_media(
        session, shop_id=env["shop"].id, section_id="wallet", media_type="photo", file_id="wallet-photo"
    )
    await session.commit()
    i = ux.MEDIA_SECTIONS.index("wallet")
    await send(callback_update(OWNER, Admin(section="decor", action="play", id=i).pack()))
    assert fake.last(SendPhoto).photo == "wallet-photo"

    from aiogram.methods import EditMessageText

    await send(callback_update(OWNER, Admin(section="decor", action="remove", id=i).pack()))
    confirm = next(d for _, d in fake.buttons(fake.last(EditMessageText)) if d and "confirm" in d)
    assert await ux.get_section_media(session, env["shop"].id, "wallet")
    await send(callback_update(OWNER, Admin(section="decor", action="cancel", id=i).pack()))
    assert any(d and "play" in d for _, d in fake.buttons(fake.last(EditMessageText)))
    await send(callback_update(OWNER, confirm))
    assert await ux.get_section_media(session, env["shop"].id, "wallet")
    await send(callback_update(OWNER, Admin(section="decor", action="remove", id=i).pack()))
    confirm = next(d for _, d in fake.buttons(fake.last(EditMessageText)) if d and "confirm" in d)
    await send(callback_update(OWNER, confirm))
    assert not await ux.get_section_media(session, env["shop"].id, "wallet")


@pytest.mark.parametrize("returning", [True, False])
async def test_tariff_entry(monkeypatch, returning) -> None:  # type: ignore[no-untyped-def]
    from paurubot.bot.routers import shop
    from paurubot.i18n import Texts

    banner = AsyncMock()
    monkeypatch.setattr(foxima, "send_section_banner", banner)
    monkeypatch.setattr(shop, "show", AsyncMock())
    monkeypatch.setattr(shop, "priced", AsyncMock(return_value=[]))
    call = callback_update(UID, "b:loc:0:0:0:0::0").callback_query
    await shop.plans_or_durations(
        call,
        AsyncMock(),
        SimpleNamespace(id=1),
        SimpleNamespace(shop_id=1),
        Texts("fa"),
        [],
        back_cb="x",
        loc=0,
        cat=0,
        every=True,
        returning=returning,
    )
    assert banner.await_count == int(not returning)
