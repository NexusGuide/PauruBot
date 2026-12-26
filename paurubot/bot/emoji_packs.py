"""Read-only Telegram emoji pack browser used by the appearance menu."""

from __future__ import annotations

import html
import re

from aiogram.types import InlineKeyboardMarkup, StickerSet
from aiogram.utils.keyboard import InlineKeyboardBuilder

from paurubot.bot.callbacks import Admin
from paurubot.i18n import Texts


def pack_name(text: str) -> str | None:
    match = re.fullmatch(
        r"(?:https?://)?(?:www\.)?(?:t|telegram)\.me/(?:addemoji|addstickers)/([a-z][a-z0-9_]{0,63})/?(?:\?\S*)?",
        text.strip(),
        re.IGNORECASE | re.ASCII,
    )
    return match[1] if match else None


def extract(pack: StickerSet) -> list[list[str]]:
    if pack.sticker_type != "custom_emoji":
        return []
    seen = set()
    result = []
    for sticker in pack.stickers:
        uid = sticker.custom_emoji_id or ""
        if uid in seen or not re.fullmatch(r"[0-9]{1,30}", uid):
            continue
        seen.add(uid)
        result.append([uid, sticker.emoji or "⭐"])
    return result


def page(
    t: Texts, title: str, rows: list[list[str]], index: int, token: int
) -> tuple[str, InlineKeyboardMarkup]:
    count = (len(rows) + 9) // 10
    index = max(0, min(index, count - 1))
    lines = [f"<b>{html.escape(title)}</b> · {index + 1}/{count}"]
    for pos, (uid, emoji) in enumerate(rows[10 * index : 10 * index + 10], 10 * index + 1):
        lines.append(f'{pos}. <tg-emoji emoji-id="{uid}">{html.escape(emoji)}</tg-emoji>  <code>{uid}</code>')
    kb = InlineKeyboardBuilder()
    for label, dest in (("‹", index - 1), ("›", index + 1)):
        if 0 <= dest < count:
            kb.button(text=label, callback_data=Admin(section="pack", action="page", id=token, page=dest))
        else:
            kb.button(text="·", callback_data=Admin(section="pack", action="noop"))
    kb.button(text=t("btn_back"), callback_data=Admin(section="pack", action="back"))
    kb.adjust(2, 1)
    return "\n".join(lines), kb.as_markup()
