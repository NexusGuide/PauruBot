"""Periodic maintenance jobs for the Foxima Full-Parity Extension Pack."""

from __future__ import annotations

import logging
from datetime import timedelta

from sqlalchemy import select, update

from paurubot.core import settings as shop_settings
from paurubot.db.base import utcnow
from paurubot.db.models import Payment, PaymentStatus, Shop
from paurubot.db.models.foxima import PublicTrustQueue
from paurubot.db.session import get_sessionmaker
from paurubot.foxima import ux as fx_ux
from paurubot.worker.runner import every

log = logging.getLogger(__name__)


@every(120, name="foxima_temp_texts_sweep")
async def sweep_temporary_texts() -> None:
    """Auto-revert expired temporary bot texts (1 min – 72h TTL)."""
    async with get_sessionmaker()() as session:
        removed = await fx_ux.sweep_expired_temporary_texts(session)
        await session.commit()
        if removed:
            log.info("reverted expired temporary bot texts", extra={"count": removed})


@every(300, name="foxima_card_unverified_sweep")
async def sweep_unverified_card_receipts() -> None:
    """Expire unverified card-to-card payments past card_unverified_expire_minutes."""
    async with get_sessionmaker()() as session:
        shops = list((await session.execute(select(Shop.id))).scalars().all())
        for shop_id in shops:
            cfg = await shop_settings.load(session, int(shop_id))
            mins = int(cfg.get("card_unverified_expire_minutes") or 0)
            if mins <= 0:
                continue
            cutoff = utcnow() - timedelta(minutes=mins)
            await session.execute(
                update(Payment)
                .where(
                    Payment.shop_id == shop_id,
                    Payment.provider == "card",
                    Payment.status == PaymentStatus.VERIFYING,
                    Payment.created_at <= cutoff,
                )
                .values(status=PaymentStatus.EXPIRED)
            )
        await session.commit()


@every(60, name="foxima_trust_queue_drain")
async def drain_trust_channel_queue() -> None:
    """Send queued trust-channel posts to the shop's configured channel."""
    from aiogram.types import InlineKeyboardButton, InlineKeyboardMarkup

    from paurubot.notifications import telegram

    async with get_sessionmaker()() as session:
        pending = list(
            (
                await session.execute(
                    select(PublicTrustQueue)
                    .where(PublicTrustQueue.status == "pending")
                    .order_by(PublicTrustQueue.id.asc())
                    .limit(20)
                )
            )
            .scalars()
            .all()
        )
        if not pending:
            return
        for item in pending:
            cfg = await shop_settings.load(session, item.shop_id)
            chat_id = cfg.get("trust_channel_id")
            try:
                target = int(chat_id) if chat_id is not None else 0
            except (TypeError, ValueError):
                target = 0
            if not target:
                item.status = "skipped"
                continue
            markup = None
            if item.cta_label and item.cta_url:
                markup = InlineKeyboardMarkup(
                    inline_keyboard=[[InlineKeyboardButton(text=item.cta_label, url=item.cta_url)]]
                )
            try:
                await telegram.send_text(target, item.text, shop_id=item.shop_id, reply_markup=markup)
            except telegram.Undeliverable as exc:
                log.warning("foxima trust post failed for shop %s: %s", item.shop_id, exc)
                item.status = "failed"
            else:
                item.status = "sent"
                item.sent_at = utcnow()
        await session.commit()


@every(86400, name="foxima_telemetry_prune")
async def prune_telemetry_and_queue() -> None:
    """Keep telemetry 30 days and finished trust posts 90 days; the tables must not grow forever."""
    from datetime import timedelta

    from sqlalchemy import delete

    from paurubot.db.models.foxima import ClientTelemetryEvent

    now = utcnow()
    async with get_sessionmaker()() as session:
        await session.execute(
            delete(ClientTelemetryEvent).where(ClientTelemetryEvent.created_at < now - timedelta(days=30))
        )
        await session.execute(
            delete(PublicTrustQueue).where(
                PublicTrustQueue.status != "pending",
                PublicTrustQueue.created_at < now - timedelta(days=90),
            )
        )
        await session.commit()
