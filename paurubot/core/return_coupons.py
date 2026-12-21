"""Private win-back coupons, at most once per uninterrupted absence."""

from datetime import timedelta

from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core.event_coupon import issue
from paurubot.db.base import utcnow
from paurubot.db.models import Customer, DiscountCode, Order


async def send_due(session: AsyncSession, shop_id: int, percent: int) -> int:
    if not 1 <= percent <= 90:
        return 0
    cutoff = utcnow() - timedelta(days=30)
    given = (
        select(DiscountCode.id)
        .where(
            DiscountCode.shop_id == shop_id,
            DiscountCode.customer_id == Customer.id,
            DiscountCode.note.like("return:%"),
            DiscountCode.created_at >= Customer.last_seen_at,
        )
        .exists()
    )
    recent = (
        select(Order.id)
        .where(Order.shop_id == shop_id, Order.customer_id == Customer.id, Order.completed_at >= cutoff)
        .exists()
    )
    rows = await session.scalars(
        select(Customer)
        .where(
            Customer.shop_id == shop_id,
            Customer.last_seen_at <= cutoff,
            Customer.telegram_id > 0,
            Customer.is_banned.is_(False),
            Customer.blocked_bot_at.is_(None),
            Customer.marketing_opt_out.is_(False),
            ~given,
            ~recent,
        )
        .order_by(Customer.id)
        .limit(100)
        .with_for_update(skip_locked=True)
    )
    count = 0
    for customer in rows:
        if customer.last_seen_at and await issue(
            session, customer, percent, f"return:{customer.last_seen_at.isoformat()}"
        ):
            count += 1
    return count
