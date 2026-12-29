"""Per-customer Telegram service list preferences."""

from __future__ import annotations

from aiogram.types import InlineKeyboardMarkup
from aiogram.utils.keyboard import InlineKeyboardBuilder

from paurubot import kv
from paurubot.bot.callbacks import Svc
from paurubot.bot.keyboards import _markup
from paurubot.db.models import Customer
from paurubot.i18n import Texts
from paurubot.native import core as native

DEFAULTS = {"name": 1, "panel": 0, "volume": 0, "prefix": 0, "columns": 1, "rows": 8}
MAXIMUM = {"rows": 20, "columns": 8}


async def layout(
    customer: Customer, field: str = "", value: int = 0, *, active: bool = True
) -> dict[str, int]:
    key = f"service_layout:{customer.shop_id}:{customer.id}:{customer.telegram_id}"
    redis = kv.get_redis()
    if active and field in DEFAULTS and int(field in MAXIMUM) <= value <= MAXIMUM.get(field, 1):
        await redis.hset(key, field, str(value))
    raw = await redis.hgetall(key)
    return {k: int(raw.get(k, v)) for k, v in DEFAULTS.items()}


def controls(t: Texts, prefs: dict[str, int], active: bool) -> InlineKeyboardMarkup:
    if native is not None:
        return _markup(
            t,
            native.kb_controls(
                [(field, t(f"layout_{field}"), v) for field, v in prefs.items()] if active else []
            ),
        )
    kb = InlineKeyboardBuilder()
    if active:
        for field, v in prefs.items():
            label = t(f"layout_{field}")
            if field in MAXIMUM:
                for text, target in (("−", v - 1), (f"{label} {v}", v), ("+", v + 1)):
                    kb.button(
                        text=text,
                        callback_data=Svc(action="layout_" + field, value=target if target > 0 else v),
                    )
            else:
                kb.button(
                    text=("✅ " if v else "▫️ ") + label,
                    callback_data=Svc(action="layout_" + field, value=1 - v),
                )
    kb.button(text=t("btn_back"), callback_data=Svc(action="list"))
    kb.adjust(2, 2, 3, 3, 1)
    return kb.as_markup()


def page_shape(prefs: dict[str, int]) -> tuple[int, int]:
    """Prioritize the selected row count and leave room for navigation."""
    if native is not None:
        rows, columns = native.kb_page_shape(prefs["rows"], prefs["columns"])
        return rows, columns
    rows = max(1, min(20, prefs["rows"]))
    return rows, max(1, min(8, prefs["columns"], 90 // rows))
