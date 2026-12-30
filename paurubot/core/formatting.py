from __future__ import annotations

import html
from datetime import UTC, datetime

from paurubot.config import get_settings
from paurubot.native import core as native

GB = 1024**3


def esc(value: object) -> str:
    return html.escape(str(value), quote=False)


def money(amount: int | None) -> str:
    n = int(amount or 0)
    if native is not None and -(2**63) <= n < 2**63:
        return str(native.money(n))
    return f"{n:,}"


# Extended Arabic-Indic (U+06F0..) and Arabic-Indic (U+0660..) digits, built from code points.
_EXT_DIGITS = "".join(chr(0x06F0 + i) for i in range(10))
_ARABIC_DIGITS = "".join(chr(0x0660 + i) for i in range(10))
_NATIVE_DIGITS = frozenset("0123456789" + _EXT_DIGITS + _ARABIC_DIGITS)
PERSIAN_DIGITS = str.maketrans("0123456789", _EXT_DIGITS)
LATIN_DIGITS = str.maketrans(_EXT_DIGITS + _ARABIC_DIGITS, "0123456789" * 2)


def native_digits_supported(text: str) -> bool:
    """Keep Python's Unicode fallback for digits outside the native parser's alphabets."""
    return all(not ch.isdigit() or ch in _NATIVE_DIGITS for ch in text)


def to_latin_digits(text: str) -> str:
    if native is not None and isinstance(text, str):
        return str(native.latin(text))
    return text.translate(LATIN_DIGITS)


def parse_int(text: str | None) -> int | None:
    if not text:
        return None
    if native is not None and native_digits_supported(text):
        parsed: int | None = native.flow_integer(text)
        return parsed
    cleaned = to_latin_digits(text).strip().replace(",", "").replace("\u066c", "").replace(" ", "")
    if cleaned.removeprefix("-").isdecimal() and len(cleaned) <= 15:
        return int(cleaned)
    return None


def size(num_bytes: int | None) -> str:
    value = float(num_bytes or 0)
    if native is not None and isinstance(num_bytes, (int, type(None))):
        return str(native.size(value))
    for unit in ("B", "KB", "MB", "GB", "TB"):
        if value < 1024 or unit == "TB":
            if unit in ("B", "KB"):
                return f"{value:.0f} {unit}"
            return f"{value:.2f} {unit}".replace(".00 ", " ")
        value /= 1024
    return f"{value:.2f} TB"


def gregorian_to_jalali(gy: int, gm: int, gd: int) -> tuple[int, int, int]:
    if native is not None and 1 <= gy <= 9999 and 1 <= gm <= 12 and 1 <= gd <= 31:
        year, month, day = native.jalali(gy, gm, gd)
        return year, month, day
    g_days = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334]
    gy2 = gy + 1 if gm > 2 else gy
    days = (
        355666
        + (365 * gy)
        + ((gy2 + 3) // 4)
        - ((gy2 + 99) // 100)
        + ((gy2 + 399) // 400)
        + gd
        + g_days[gm - 1]
    )
    jy = -1595 + (33 * (days // 12053))
    days %= 12053
    jy += 4 * (days // 1461)
    days %= 1461
    if days > 365:
        jy += (days - 1) // 365
        days = (days - 1) % 365
    if days < 186:
        jm = 1 + (days // 31)
        jd = 1 + (days % 31)
    else:
        jm = 7 + ((days - 186) // 30)
        jd = 1 + ((days - 186) % 30)
    return jy, jm, jd


def local(dt: datetime) -> datetime:
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=UTC)
    return dt.astimezone(get_settings().tz)


def jdate(dt: datetime | None, with_time: bool = False) -> str:
    if dt is None:
        return "-"
    loc = local(dt)
    jy, jm, jd = gregorian_to_jalali(loc.year, loc.month, loc.day)
    text = f"{jy:04d}/{jm:02d}/{jd:02d}"
    if with_time:
        text += f" {loc.hour:02d}:{loc.minute:02d}"
    return text


def days_left(expire_at: datetime | None, now: datetime | None = None) -> int | None:
    if expire_at is None:
        return None
    now = now or datetime.now(UTC)
    if native is not None:
        delta = expire_at - now
        return int(native.flow_days_left((delta.days * 86400 + delta.seconds) * 1000000 + delta.microseconds))
    seconds = (expire_at - now).total_seconds()
    if seconds <= 0:
        return 0
    return int(seconds // 86400) + (1 if seconds % 86400 else 0)


def processing_key(params: dict[str, object] | None) -> tuple[str, dict[str, str]]:
    """Locale key (and its values) telling the customer what happens to a paid order next."""
    if native is not None:
        settings = params or {}
        key = str(
            native.flow_processing(
                bool(settings.get("queued")),
                bool(settings.get("volume_only")),
                bool(settings.get("queued_until")),
                bool(settings.get("fixed_start")),
            )
        )
        if key in {"renew_fixed", "renew_queued"}:
            return key, {"date": jdate(datetime.fromisoformat(str(settings["queued_until"])), with_time=True)}
        return key, {}
    if params and params.get("volume_only") and params.get("queued"):
        return "renew_volume_wait", {}
    until = (params or {}).get("queued_until")
    if (params or {}).get("queued") and until:
        return ("renew_fixed" if (params or {}).get("fixed_start") else "renew_queued"), {
            "date": jdate(datetime.fromisoformat(str(until)), with_time=True)
        }
    return "order_processing", {}
