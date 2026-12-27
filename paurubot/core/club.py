"""Club points never touch the payment ledger. Caller owns commit."""

from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.models import Customer
from paurubot.db.models.growth import ClubEntry


async def post(db: AsyncSession, c: Customer, delta: int, event: str, reason: str) -> bool:
    if not delta or not reason.strip() or not event or len(event) > 128:
        raise ValueError("invalid club entry")
    await db.flush()
    balance = await db.scalar(
        select(Customer.club_points)
        .where(Customer.id == c.id, Customer.shop_id == c.shop_id)
        .with_for_update()
    )
    if balance is None:
        raise ValueError("unknown club member")
    if await db.scalar(
        select(ClubEntry.id).where(
            ClubEntry.shop_id == c.shop_id, ClubEntry.customer_id == c.id, ClubEntry.event == event
        )
    ):
        return False
    c.club_points = int(balance) + delta
    db.add(
        ClubEntry(
            shop_id=c.shop_id,
            customer_id=c.id,
            delta=delta,
            balance=c.club_points,
            event=event,
            reason=reason.strip()[:180],
        )
    )
    await db.flush()
    if c.is_reseller:
        return True
    from paurubot.core import growth, settings

    cfg = await settings.load(db, c.shop_id)
    if cfg.get("club_tiers") and cfg.get("loyalty_enabled"):
        await growth.refresh_tier(db, c, cfg)
    return True


async def history(db: AsyncSession, c: Customer, before: int | None = None) -> list[ClubEntry]:
    query = select(ClubEntry).where(ClubEntry.shop_id == c.shop_id, ClubEntry.customer_id == c.id)
    if before:
        query = query.where(ClubEntry.id < before)
    return list(await db.scalars(query.order_by(ClubEntry.id.desc()).limit(11)))
