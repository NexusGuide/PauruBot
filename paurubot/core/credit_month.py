"""Period close runs before posting the next charge, under the billing profile lock."""

from datetime import UTC, datetime, timedelta

from sqlalchemy import func, select
from sqlalchemy.dialects.postgresql import insert
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core import settings
from paurubot.db.models.tenancy import CreditMonth, ResellerProfile


async def close(session: AsyncSession, profile: ResellerProfile, now: datetime) -> None:
    if not profile.is_metered or profile.credit_limit <= 0:
        return
    cutoff = now.astimezone(UTC).replace(day=1, hour=0, minute=0, second=0, microsecond=0)
    if profile.created_at >= cutoff or (profile.last_billed_at and profile.last_billed_at >= cutoff):
        return
    if not await settings.get(session, profile.shop_id, "credit_monthly"):
        return
    # Only newly outstanding principal belongs to this statement.
    previous = await session.scalar(
        select(func.sum(CreditMonth.remaining)).where(
            CreditMonth.profile_id == profile.id, CreditMonth.cutoff < cutoff
        )
    )
    amount = max(0, profile.billing_debt - int(previous or 0))
    days = int(await settings.get(session, profile.shop_id, "credit_due_days"))
    await session.execute(
        insert(CreditMonth)
        .values(
            profile_id=profile.id,
            cutoff=cutoff,
            due=cutoff + timedelta(days=days),
            amount=amount,
            remaining=amount,
            noticed=-1,
        )
        .on_conflict_do_nothing(index_elements=["profile_id", "cutoff"])
    )


async def recent(session: AsyncSession, profile: ResellerProfile) -> list[CreditMonth]:
    return list(
        await session.scalars(
            select(CreditMonth)
            .where(CreditMonth.profile_id == profile.id)
            .order_by(CreditMonth.cutoff.desc())
            .limit(6)
        )
    )


async def outstanding(
    session: AsyncSession, profile: ResellerProfile, *, lock: bool = False
) -> list[CreditMonth]:
    query = (
        select(CreditMonth)
        .where(CreditMonth.profile_id == profile.id, CreditMonth.remaining > 0)
        .order_by(CreditMonth.cutoff)
    )
    if lock:
        query = query.with_for_update().execution_options(populate_existing=True)
    return list(await session.scalars(query))


async def allocate(session: AsyncSession, profile: ResellerProfile, charged: int) -> None:
    if charged <= 0:
        return
    for row in await outstanding(session, profile, lock=True):
        part = min(charged, row.remaining)
        row.remaining -= part
        charged -= part
        if not charged:
            break
    await session.flush()


def step(row: CreditMonth, now: datetime) -> int:
    if row.remaining <= 0 or now < row.due:
        return 0
    days = (now - row.due).days
    return 4 if days >= 14 else 3 if days >= 7 else 2 if days >= 3 else 1


async def restrictions(session: AsyncSession, profile: ResellerProfile, now: datetime) -> tuple[int, int]:
    if (
        not profile.is_metered
        or not profile.billing_debt
        or not await settings.get(session, profile.shop_id, "credit_monthly")
    ):
        return 0, profile.credit_limit
    rows = await outstanding(session, profile)
    level = max((step(i, now) for i in rows), default=0)
    # Freeze further borrowing at outstanding principal, never enlarge the configured limit.
    ceiling = min(profile.credit_limit, sum(i.remaining for i in rows)) if level else profile.credit_limit
    return level, 0 if level == 4 else ceiling


async def blocked(session: AsyncSession, profile: ResellerProfile, kind: str, now: datetime) -> bool:
    level, _ = await restrictions(session, profile, now)
    return level >= 3 or (level >= 2 and kind in {"purchase", "trial", "account_purchase"})


async def notify(session: AsyncSession, profile: ResellerProfile, now: datetime) -> None:
    from paurubot.worker import queue

    if (
        not profile.billing_debt
        or not profile.is_metered
        or not await settings.get(session, profile.shop_id, "credit_monthly")
    ):
        return
    for row in await outstanding(session, profile, lock=True):
        level = step(row, now)
        if row.noticed >= level:
            continue
        await queue.enqueue(
            session,
            "notify",
            "reseller_notice",
            {"profile_id": profile.id, "notice": "credit", "statement": row.id, "level": level},
            shop_id=profile.shop_id,
            dedupe_key=f"credit:{row.id}:{level}",
        )
        row.noticed = level
    await session.flush()
