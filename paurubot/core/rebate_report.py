from datetime import datetime

from sqlalchemy import func, select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.models import LedgerAccount, LedgerEntry, LedgerJournal


async def report(db: AsyncSession, shop_id: int, start: datetime) -> dict[str, tuple[int, int]]:
    end = start.replace(month=start.month % 12 + 1, year=start.year + int(start.month == 12))
    key = LedgerJournal.idempotency_key
    result = {}
    for source in ("order", "payment"):
        for suffix in ("cashback", "cashback:reverse"):
            count, total = (
                await db.execute(
                    select(func.count(LedgerEntry.id), func.sum(LedgerEntry.amount))
                    .select_from(LedgerEntry)
                    .join(LedgerAccount, LedgerAccount.id == LedgerEntry.account_id)
                    .join(LedgerJournal, LedgerJournal.id == LedgerEntry.journal_id)
                    .where(
                        LedgerAccount.shop_id == shop_id,
                        LedgerAccount.customer_id.is_not(None),
                        LedgerJournal.shop_id == shop_id,
                        LedgerJournal.created_at >= start,
                        LedgerJournal.created_at < end,
                        key.like(f"{source}:%:{suffix}"),
                    )
                )
            ).one()
            result[f"{source}:{suffix}"] = (int(count), int(total or 0))
    return result
