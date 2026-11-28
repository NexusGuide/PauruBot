"""Security & operations extensions: Anti-Spam sliding window + mute, Card Whitelist/Block/Exceptions,
Independent Telegram/Panel Proxies, and Masked Web Log Viewer."""

from __future__ import annotations

import os
import re
import time
from collections import defaultdict, deque
from dataclasses import dataclass
from pathlib import Path
from typing import Any
from urllib.parse import urlsplit

from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.models.foxima import CardAccessRule

SECRET_PATTERNS: tuple[tuple[re.Pattern[str], str], ...] = (
    (re.compile(r"\b\d{8,12}:[A-Za-z0-9_-]{30,}\b"), "[REDACTED_BOT_TOKEN]"),
    (re.compile(r'(?i)(authorization\s*[:=]\s*bearer\s+)[^\s"\']+'), r"\1[REDACTED]"),
    (
        re.compile(r'(?i)((?:api[_-]?key|secret|token|password|pin)\s*[:=]\s*["\']?)[^\s"\',;]+'),
        r"\1[REDACTED]",
    ),
    (re.compile(r"\b(?:\d[ -]?){16}\b"), "[REDACTED_CARD]"),
)

ALLOWED_PROXY_SCHEMES = {"http", "https", "socks5", "socks5h"}


@dataclass(slots=True)
class AntiSpamVerdict:
    allowed: bool
    muted_seconds_left: int = 0
    just_muted: bool = False


class AntiSpamTracker:
    """In-memory per-(shop, telegram_id) sliding-window anti-spam & temporary mute."""

    def __init__(self) -> None:
        self._hits: dict[tuple[int, int], deque[float]] = defaultdict(deque)
        self._muted_until: dict[tuple[int, int], float] = {}

    def check(
        self,
        *,
        shop_id: int,
        telegram_id: int,
        max_messages: int,
        window_seconds: int,
        mute_seconds: int,
        now: float | None = None,
    ) -> AntiSpamVerdict:
        ts = time.monotonic() if now is None else now
        key = (shop_id, telegram_id)
        until = self._muted_until.get(key, 0.0)
        if until > ts:
            return AntiSpamVerdict(False, muted_seconds_left=max(1, int(until - ts)))
        bucket = self._hits[key]
        cutoff = ts - max(1, int(window_seconds))
        while bucket and bucket[0] < cutoff:
            bucket.popleft()
        bucket.append(ts)
        if len(bucket) > max(1, int(max_messages)):
            mute_for = max(5, int(mute_seconds))
            self._muted_until[key] = ts + mute_for
            bucket.clear()
            return AntiSpamVerdict(False, muted_seconds_left=mute_for, just_muted=True)
        return AntiSpamVerdict(True)

    def clear(self, shop_id: int, telegram_id: int) -> None:
        key = (shop_id, telegram_id)
        self._hits.pop(key, None)
        self._muted_until.pop(key, None)


antispam = AntiSpamTracker()


def validate_proxy_url(url: str) -> str:
    cleaned = (url or "").strip()
    if not cleaned:
        return ""
    parsed = urlsplit(cleaned)
    if parsed.scheme.lower() not in ALLOWED_PROXY_SCHEMES or not parsed.hostname:
        raise ValueError("invalid_proxy_url")
    return cleaned


def resolve_telegram_proxy(cfg: dict[str, Any]) -> str | None:
    if not cfg.get("proxy_telegram_enabled"):
        return None
    url = str(cfg.get("proxy_telegram_url") or "").strip()
    return url or None


def resolve_panel_proxy(cfg: dict[str, Any]) -> str | None:
    if not cfg.get("proxy_panel_enabled"):
        return None
    url = str(cfg.get("proxy_panel_url") or "").strip()
    return url or None


def normalize_card(card_number: str) -> str:
    return re.sub(r"\D+", "", card_number or "")


async def filter_cards_for_customer(
    session: AsyncSession,
    *,
    shop_id: int,
    customer_id: int,
    cards: list[dict[str, Any]],
) -> list[dict[str, Any]]:
    if not cards:
        return []
    rules = list(
        (await session.execute(select(CardAccessRule).where(CardAccessRule.shop_id == shop_id)))
        .scalars()
        .all()
    )
    whitelists: dict[str, set[int]] = defaultdict(set)
    blocked_for_user: set[str] = set()
    for r in rules:
        num = normalize_card(r.card_number)
        if r.rule_kind == "whitelist":
            whitelists[num].add(int(r.customer_id))
        elif r.rule_kind == "block" and int(r.customer_id) == customer_id:
            blocked_for_user.add(num)

    visible: list[dict[str, Any]] = []
    for card in cards:
        num = normalize_card(str(card.get("number") or card.get("card") or ""))
        if not num:
            continue
        if num in blocked_for_user:
            continue
        if num in whitelists and customer_id not in whitelists[num]:
            continue
        visible.append(card)
    return visible


async def is_card_auto_approve_excluded(
    session: AsyncSession, *, shop_id: int, customer_id: int, card_number: str = ""
) -> bool:
    num = normalize_card(card_number)
    rows = list(
        (
            await session.execute(
                select(CardAccessRule).where(
                    CardAccessRule.shop_id == shop_id,
                    CardAccessRule.customer_id == customer_id,
                    CardAccessRule.rule_kind == "auto_exception",
                )
            )
        )
        .scalars()
        .all()
    )
    for row in rows:
        target = normalize_card(row.card_number)
        if not target or not num or target == num:
            return True
    return False


def mask_log_text(text: str) -> str:
    out = text
    for pattern, replacement in SECRET_PATTERNS:
        out = pattern.sub(replacement, out)
    return out


def _safe_log_path(log_dir: Path, filename: str) -> Path:
    if not filename or "/" in filename or "\\" in filename or ".." in filename:
        raise ValueError("invalid_log_filename")
    base = log_dir.resolve()
    candidate = (base / filename).resolve()
    if candidate.parent != base or not candidate.is_file():
        raise FileNotFoundError(filename)
    return candidate


def list_log_files(log_dir: str | Path) -> list[dict[str, Any]]:
    base = Path(log_dir)
    if not base.is_dir():
        return []
    files: list[dict[str, Any]] = []
    for entry in sorted(base.iterdir(), key=lambda p: p.name):
        if entry.is_file() and entry.suffix.lower() in {".log", ".txt", ".jsonl"}:
            st = entry.stat()
            files.append({"name": entry.name, "size": st.st_size, "mtime": int(st.st_mtime)})
    return files


def read_masked_logs(
    log_dir: str | Path,
    filename: str,
    *,
    errors_only: bool = False,
    query: str = "",
    tail_lines: int = 200,
) -> list[str]:
    path = _safe_log_path(Path(log_dir), filename)
    limit = max(1, min(2000, int(tail_lines)))
    raw_lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
    q = (query or "").strip().lower()
    matched: list[str] = []
    for line in raw_lines:
        low = line.lower()
        if errors_only and not any(
            tok in low for tok in ("error", "critical", "exception", "traceback", "fatal")
        ):
            continue
        if q and q not in low:
            continue
        matched.append(mask_log_text(line))
    return matched[-limit:]


def default_log_dir() -> Path:
    return Path(os.environ.get("PAURUBOT_LOG_DIR", "/var/log/paurubot"))
