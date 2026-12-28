"""Foxima UX modules: Telegram Rich Table Builder (no Premium required), 10-Section Media, Account Layout,
Per-Screen Button Colors, Temporary Bot Texts, UI Decor Cleanup, and Trust Channel Event Queue."""

from __future__ import annotations

from datetime import timedelta
from html import escape
from typing import Any

from sqlalchemy import delete, select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.base import utcnow
from paurubot.db.models.foxima import (
    PublicTrustQueue,
    SectionMedia,
    TemporaryBotText,
    UiDecorMessage,
)
from paurubot.native import core as native

MEDIA_SECTIONS: tuple[str, ...] = (
    "start",
    "buy",
    "renew",
    "trial",
    "services",
    "wallet",
    "support",
    "tariffs",
    "help",
    "card",
)

TRUST_EVENTS: tuple[str, ...] = (
    "new_sub",
    "renewal",
    "extra_gb",
    "extra_days",
    "wallet_topup",
)

# `label` is an i18n key, resolved by the caller with the shop's texts; the shipped
# wording lives in paurubot/i18n/*.json like every other bot string.
ACCOUNT_BUTTON_REGISTRY: dict[str, dict[str, str]] = {
    "crypto_review": {"label": "acct_crypto_review", "condition": "crypto_enabled"},
    "tickets": {"label": "btn_tickets", "condition": "always"},
    "orders": {"label": "btn_my_orders", "condition": "always"},
    "codes": {"label": "btn_my_codes", "condition": "always"},
    "back": {"label": "btn_back", "condition": "always"},
    "pending_payments": {"label": "fx_acct_pending_payments", "condition": "has_pending_payments"},
    "topup": {"label": "fx_acct_topup", "condition": "always"},
    "wallet_transfer": {"label": "fx_acct_wallet_transfer", "condition": "wallet_transfer_enabled"},
    "gift_code": {"label": "fx_acct_gift_code", "condition": "always"},
    "transactions": {"label": "fx_acct_transactions", "condition": "always"},
    "referrals": {"label": "fx_acct_referrals", "condition": "referral_enabled"},
    "wheel": {"label": "fx_acct_wheel", "condition": "wheel_enabled"},
    "phone_verify": {"label": "fx_acct_phone_verify", "condition": "needs_phone"},
}

SERVICE_KEYBOARD_SCREENS: dict[str, list[str]] = {
    "common": ["back", "home", "cancel", "confirm"],
    "service_detail": [
        "sub_link",
        "qr",
        "renew",
        "extra_gb",
        "extra_days",
        "move",
        "revoke",
        "note",
        "dispute",
        "delete",
    ],
    "gateways": [
        "card",
        "zarinpal",
        "zibal",
        "aqayepardakht",
        "tetra98",
        "variza",
        "bbc",
        "cardpay",
        "abangateway",
        "blupal",
        "tronado",
        "cubepay",
        "atlaspay",
        "tonpay",
        "rialit",
        "tetraminator",
        "nowpayments",
        "plisio",
        "stars",
        "crypto_manual",
    ],
}


def _pairs(rows: list[dict[str, str]]) -> list[tuple[str, str]]:
    return [(str(r.get("label") or ""), str(r.get("value") or "")) for r in rows]


def render_table_html(
    rows: list[dict[str, str]],
    *,
    title: str = "",
    footer: str = "",
    use_blockquote: bool = True,
) -> str:
    """Render structured key-value rows as a clean Telegram HTML table (no Premium needed)."""
    if native is not None:
        return str(native.message_table(_pairs(rows), title, footer, use_blockquote)[0])
    parts: list[str] = []
    if title.strip():
        parts.append(f"<b>{escape(title.strip())}</b>")
    rendered_rows: list[str] = []
    for row in rows:
        label = escape(str(row.get("label") or "").strip())
        value = escape(str(row.get("value") or "").strip())
        if not label and not value:
            continue
        if label and value:
            rendered_rows.append(f"▫️ <b>{label}:</b> <code>{value}</code>")
        elif label:
            rendered_rows.append(f"▫️ <b>{label}</b>")
        else:
            rendered_rows.append(f"▫️ {value}")
    if rendered_rows:
        body = "\n".join(rendered_rows)
        parts.append(f"<blockquote>{body}</blockquote>" if use_blockquote else body)
    if footer.strip():
        parts.append(escape(footer.strip()))
    return "\n\n".join(parts)


def render_table_plain(rows: list[dict[str, str]], *, title: str = "", footer: str = "") -> str:
    """Plain-text fallback for the Telegram Table Builder."""
    if native is not None:
        return str(native.message_table(_pairs(rows), title, footer, False)[1])
    lines: list[str] = []
    if title.strip():
        lines.append(title.strip())
        lines.append("─" * min(28, max(12, len(title.strip()))))
    for row in rows:
        label = str(row.get("label") or "").strip()
        value = str(row.get("value") or "").strip()
        if label and value:
            lines.append(f"• {label}: {value}")
        elif label or value:
            lines.append(f"• {label or value}")
    if footer.strip():
        lines.append("")
        lines.append(footer.strip())
    return "\n".join(lines)


def default_account_layout() -> list[list[dict[str, str]]]:
    return [
        [{"id": key, "style": "none"} for key in row]
        for row in (
            ("pending_payments", "crypto_review"),
            ("topup", "transactions"),
            ("gift_code", "wallet_transfer"),
            ("codes", "orders"),
            ("tickets",),
            ("back",),
        )
    ]


def normalize_account_layout(raw: Any) -> list[list[dict[str, str]]]:
    if not isinstance(raw, list):
        return default_account_layout()
    valid_styles = {"none", "primary", "success", "danger"}
    seen: set[str] = set()
    rows: list[list[dict[str, str]]] = []
    for row in raw:
        if not isinstance(row, list):
            continue
        clean_row: list[dict[str, str]] = []
        for item in row:
            if isinstance(item, str):
                btn_id, style = item, "none"
            elif isinstance(item, dict):
                btn_id = str(item.get("id") or "")
                style = str(item.get("style") or "none")
            else:
                continue
            if btn_id not in ACCOUNT_BUTTON_REGISTRY or btn_id in seen:
                continue
            seen.add(btn_id)
            clean_row.append({"id": btn_id, "style": style if style in valid_styles else "none"})
        if clean_row:
            rows.extend(clean_row[i : i + 8] for i in range(0, len(clean_row), 8))
    if not rows:
        return default_account_layout()
    if "back" not in seen:
        rows.append([{"id": "back", "style": "none"}])
    return rows


async def get_section_media(session: AsyncSession, shop_id: int, section_id: str) -> SectionMedia | None:
    if section_id not in MEDIA_SECTIONS:
        return None
    return (
        await session.execute(
            select(SectionMedia).where(
                SectionMedia.shop_id == shop_id,
                SectionMedia.section_id == section_id,
                SectionMedia.is_active.is_(True),
            )
        )
    ).scalar_one_or_none()


async def upsert_section_media(
    session: AsyncSession,
    *,
    shop_id: int,
    section_id: str,
    media_type: str,
    file_id: str,
    caption: str = "",
    is_active: bool = True,
) -> SectionMedia:
    if section_id not in MEDIA_SECTIONS:
        raise ValueError("unknown_section")
    mtype = media_type if media_type in {"photo", "animation", "sticker", "video"} else "photo"
    row = (
        await session.execute(
            select(SectionMedia).where(
                SectionMedia.shop_id == shop_id,
                SectionMedia.section_id == section_id,
            )
        )
    ).scalar_one_or_none()
    if row is None:
        row = SectionMedia(
            shop_id=shop_id,
            section_id=section_id,
            media_type=mtype,
            file_id=file_id.strip(),
            caption=caption,
            is_active=is_active,
        )
        session.add(row)
    else:
        row.media_type = mtype
        row.file_id = file_id.strip()
        row.caption = caption
        row.is_active = is_active
    await session.flush()
    return row


async def save_temporary_text(
    session: AsyncSession,
    *,
    shop_id: int,
    lang: str,
    text_key: str,
    original_value: str,
    temporary_value: str,
    ttl_minutes: int,
    staff_id: int | None = None,
) -> TemporaryBotText:
    minutes = int(ttl_minutes)
    if not 1 <= minutes <= 4320:
        raise ValueError("ttl_minutes_out_of_range")
    expires_at = utcnow() + timedelta(minutes=minutes)
    row = (
        await session.execute(
            select(TemporaryBotText).where(
                TemporaryBotText.shop_id == shop_id,
                TemporaryBotText.lang == lang,
                TemporaryBotText.text_key == text_key,
            )
        )
    ).scalar_one_or_none()
    if row is None:
        row = TemporaryBotText(
            shop_id=shop_id,
            lang=lang,
            text_key=text_key,
            original_value=original_value,
            temporary_value=temporary_value,
            expires_at=expires_at,
            created_by_staff_id=staff_id,
        )
        session.add(row)
    else:
        row.temporary_value = temporary_value
        row.expires_at = expires_at
        row.created_by_staff_id = staff_id
    await session.flush()
    return row


async def sweep_expired_temporary_texts(session: AsyncSession, shop_id: int | None = None) -> int:
    stmt = delete(TemporaryBotText).where(TemporaryBotText.expires_at <= utcnow())
    if shop_id is not None:
        stmt = stmt.where(TemporaryBotText.shop_id == shop_id)
    res = await session.execute(stmt)
    return int(getattr(res, "rowcount", 0) or 0)


async def record_decor_message(
    session: AsyncSession, *, shop_id: int, telegram_id: int, message_id: int, kind: str = "banner"
) -> None:
    session.add(
        UiDecorMessage(shop_id=shop_id, telegram_id=telegram_id, message_id=message_id, kind=kind[:32])
    )
    await session.flush()


async def pop_decor_message_ids(session: AsyncSession, *, shop_id: int, telegram_id: int) -> list[int]:
    rows = list(
        (
            await session.execute(
                select(UiDecorMessage).where(
                    UiDecorMessage.shop_id == shop_id,
                    UiDecorMessage.telegram_id == telegram_id,
                )
            )
        )
        .scalars()
        .all()
    )
    ids = [int(r.message_id) for r in rows]
    for r in rows:
        await session.delete(r)
    await session.flush()
    return ids


async def enqueue_trust_event(
    session: AsyncSession,
    *,
    shop_id: int,
    cfg: dict[str, Any],
    event_kind: str,
    text: str,
    bot_username: str = "",
) -> PublicTrustQueue | None:
    if event_kind not in TRUST_EVENTS:
        return None
    if not cfg.get("trust_channel_id"):
        return None
    enabled_events = cfg.get("trust_channel_events") or {}
    if isinstance(enabled_events, dict) and enabled_events and not enabled_events.get(event_kind, False):
        return None
    cta_label = str(cfg.get("trust_channel_cta_label") or "").strip()[:64]
    cta_url = f"https://t.me/{bot_username.lstrip('@')}" if bot_username else ""
    row = PublicTrustQueue(
        shop_id=shop_id,
        event_kind=event_kind,
        text=text,
        cta_label=cta_label,
        cta_url=cta_url,
        status="pending",
    )
    session.add(row)
    await session.flush()
    return row
