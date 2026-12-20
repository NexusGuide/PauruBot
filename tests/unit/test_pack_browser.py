from types import SimpleNamespace
from typing import Any

from paurubot.bot.emoji_packs import extract, pack_name, page
from paurubot.i18n import Texts


def test_telegram_pack_links() -> None:
    assert pack_name("https://t.me/addemoji/Happy_1") == "Happy_1"
    assert pack_name("telegram.me/addstickers/Happy") == "Happy"
    assert pack_name("nottelegram.me/addemoji/Happy") is None


def test_pack_pages() -> None:
    pack: Any = SimpleNamespace(
        sticker_type="custom_emoji",
        stickers=[SimpleNamespace(custom_emoji_id=str(i), emoji="🔥") for i in [*range(1, 12), 1, "x"]],
    )
    rows = extract(pack)
    assert len(rows) == 11
    text, buttons = page(Texts("en"), "<name>", rows, 1, 123)
    assert "11." in text and "10." not in text and "&lt;name&gt;" in text
    assert buttons.inline_keyboard[0][0].callback_data
    pack.sticker_type = "regular"
    assert not extract(pack)
