"""A shop's own look in its Mini App (REF-08).

An accent colour (a preset, or a free `#rrggbb` with a readable ink chosen for it), the bot's
Telegram profile photo as the logo, and a short notice on the home screen. Each reseller bot is
its own shop, so each brands its own Mini App.
"""

from __future__ import annotations

import re
from typing import Any

from paurubot.native import core as native

# "" keeps the default blue; the palettes live in frontend/src/app/app.css ([data-accent=...]).
ACCENTS = ("", "green", "purple", "orange", "rose", "teal")
HEX = re.compile(r"^#[0-9a-fA-F]{6}$")
NOTICE_MAX = 300
LOGO_MAX_BYTES = 512 * 1024
LOGO_TTL = 6 * 3600


def clean_notice(value: Any) -> str:
    """One paragraph of plain text: whitespace folded, at most NOTICE_MAX characters."""
    if native is not None:
        return str(native.flow_notice(str(value or "")))
    text = " ".join(str(value or "").split())
    return text[:NOTICE_MAX]


def valid_accent(value: Any) -> bool:
    """A preset name, a `#rrggbb` colour, or "" for the default."""
    text = str(value or "").strip()
    if native is not None:
        return bool(native.flow_accent_valid(text))
    return text in ACCENTS or bool(HEX.match(text))


def clean_accent(value: Any) -> str:
    text = str(value or "").strip()
    if native is not None:
        return str(native.flow_accent(text))
    if text in ACCENTS:
        return text
    if HEX.match(text):
        return text.lower()
    return ""


def valid_library(data: Any) -> bool:
    if data == {}:
        return True
    if not isinstance(data, dict) or set(data) != {"active", "themes"}:
        return False
    items, active = data["themes"], data["active"]
    if (
        not isinstance(items, list)
        or len(items) > 20
        or type(active) is not int
        or not -1 <= active < len(items)
    ):
        return False
    names = set()
    for item in items:
        if not isinstance(item, dict) or set(item) != {"name", "light", "dark", "radius", "opacity"}:
            return False
        name = item["name"]
        if not isinstance(name, str) or not name.strip() or len(name) > 48 or name.strip() in names:
            return False
        names.add(name.strip())
        for field, limit in (("radius", 40), ("opacity", 100)):
            if type(item[field]) is not int or not 0 <= item[field] <= limit:
                return False
        for mode in ("light", "dark"):
            colors = item[mode]
            if not isinstance(colors, dict) or set(colors) != {"accent", "bg", "surface", "text"}:
                return False
            if not all(isinstance(c, str) and HEX.fullmatch(c) for c in colors.values()):
                return False
    return True


def view(cfg: dict[str, Any]) -> dict[str, Any]:
    accent = clean_accent(cfg.get("miniapp_accent"))
    # The app needs the two apart: a preset switches `data-accent`, a free colour sets variables.
    is_hex = bool(HEX.match(accent))
    library = cfg.get("miniapp_themes")
    extra: dict[str, Any] = {}
    if cfg.get("miniapp_theme_choice") and library and valid_library(library):
        extra["choices"] = library["themes"]
    if library and valid_library(library) and library["active"] >= 0:
        item = library["themes"][library["active"]]
        extra["theme"] = {k: v for k, v in item.items() if k != "name"}
    return {
        **extra,
        "accent": accent if accent and not is_hex else None,
        "hex": accent if is_hex else None,
        "logo": bool(cfg.get("miniapp_logo")),
        "notice": clean_notice(cfg.get("miniapp_notice")) or None,
    }
