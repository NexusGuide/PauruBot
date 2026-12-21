import pytest
from aiogram.types import ReplyKeyboardMarkup

from paurubot.bot.menu import main_menu
from paurubot.i18n import Texts


@pytest.mark.parametrize("persistent", [True, False])
@pytest.mark.parametrize("restart", [True, False])
def test_reply_options(persistent: bool, restart: bool) -> None:
    t = Texts("fa")
    cfg = {"menu_persistent": persistent, "menu_restart_row": restart}
    keyboard = main_menu(t, cfg, is_staff=True)
    assert isinstance(keyboard, ReplyKeyboardMarkup)
    assert keyboard.is_persistent == persistent
    assert [b.text for row in keyboard.keyboard for b in row].count("/start") == int(restart)
    assert keyboard.keyboard[-1][0].text == t("btn_admin")
    default = main_menu(t, {}, is_staff=False)
    assert isinstance(default, ReplyKeyboardMarkup)
    assert not default.is_persistent
    assert all(b.text != "/start" for row in default.keyboard for b in row)
