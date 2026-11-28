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
    """Drain queued trust-channel posts."""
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
            item.status = "dispatched"
            item.sent_at = utcnow()
        await session.commit()
