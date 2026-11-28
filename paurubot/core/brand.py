"""A shop's own look in its Mini App (REF-08).

An accent colour (a preset, or a free `#rrggbb` with a readable ink chosen for it), the bot's
Telegram profile photo as the logo, and a short notice on the home screen. Each reseller bot is
its own shop, so each brands its own Mini App.
"""

from __future__ import annotations

import re
from typing import Any

# "" keeps the default blue; the palettes live in frontend/src/app/app.css ([data-accent=...]).
ACCENTS = ("", "green", "purple", "orange", "rose", "teal")
HEX = re.compile(r"^#[0-9a-fA-F]{6}$")
NOTICE_MAX = 300
LOGO_MAX_BYTES = 512 * 1024
LOGO_TTL = 6 * 3600


def clean_notice(value: Any) -> str:
    """One paragraph of plain text: whitespace folded, at most NOTICE_MAX characters."""
    text = " ".join(str(value or "").split())
    return text[:NOTICE_MAX]


def valid_accent(value: Any) -> bool:
    """A preset name, a `#rrggbb` colour, or "" for the default."""
    text = str(value or "").strip()
    return text in ACCENTS or bool(HEX.match(text))


def clean_accent(value: Any) -> str:
    text = str(value or "").strip()
    if text in ACCENTS:
        return text
    if HEX.match(text):
        return text.lower()
    return ""


def view(cfg: dict[str, Any]) -> dict[str, Any]:
    accent = clean_accent(cfg.get("miniapp_accent"))
    # The app needs the two apart: a preset switches `data-accent`, a free colour sets variables.
    is_hex = bool(HEX.match(accent))
    return {
        "accent": accent if accent and not is_hex else None,
        "hex": accent if is_hex else None,
        "logo": bool(cfg.get("miniapp_logo")),
        "notice": clean_notice(cfg.get("miniapp_notice")) or None,
    }
