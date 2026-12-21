"""One private seven-day coupon per shop, recipient and business event."""

from datetime import timedelta
from uuid import NAMESPACE_URL, uuid5

from sqlalchemy.dialects.postgresql import insert
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core import marketing
from paurubot.db.base import utcnow
from paurubot.db.models import Customer, DiscountCode, DiscountKind
from paurubot.worker import queue


async def issue(session: AsyncSession, customer: Customer, percent: int, event: str) -> bool:
    if not 1 <= percent <= 90 or customer.is_banned or customer.blocked_bot_at or customer.telegram_id <= 0:
        return False
    if not await marketing.allowed(session, customer):
        return False
    # The code is bound to the recipient. The unique shop/code constraint serializes retries.
    key = f"paurubot:{customer.shop_id}:{customer.id}:{event}"
    code = "P" + uuid5(NAMESPACE_URL, key).hex[:20].upper()
    created = await session.scalar(
        insert(DiscountCode)
        .values(
            shop_id=customer.shop_id,
            customer_id=customer.id,
            code=code,
            kind=DiscountKind.PERCENT,
            value=percent,
            max_uses=1,
            per_customer_limit=1,
            expires_at=utcnow() + timedelta(days=7),
            note=event,
        )
        .on_conflict_do_nothing(index_elements=["shop_id", "code"])
        .returning(DiscountCode.id)
    )
    if created is None:
        return False
    await queue.enqueue(
        session,
        "notify",
        "private_code",
        {"customer_id": customer.id, "code": code},
        shop_id=customer.shop_id,
        dedupe_key=f"coupon:{created}",
    )
    return True
