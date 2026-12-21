"""Descriptive customer signals. Never modify a staff member's risk assessment."""

from sqlalchemy import func, or_, select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.base import utcnow
from paurubot.db.models import Customer, Payment, PaymentStatus


async def indicators(db: AsyncSession, customer: Customer) -> dict[str, int]:
    count = await db.scalar(
        select(func.count(Payment.id)).where(
            Payment.shop_id == customer.shop_id,
            Payment.customer_id == customer.id,
            Payment.provider == "card",
            Payment.status == PaymentStatus.FAILED,
            Payment.failure_reason == "rejected",
            or_(
                Payment.receipt_file_id.is_not(None),
                Payment.receipt_text.is_not(None),
                Payment.receipt_sha256.is_not(None),
            ),
        )
    )
    return {"days": max(0, (utcnow() - customer.created_at).days), "rejected": int(count or 0)}
