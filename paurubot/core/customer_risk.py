from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.audit.log import Actor, record
from paurubot.db.models import Customer

LEVELS = {"none", "low", "medium", "high"}


async def risk(
    db: AsyncSession, shop_id: int, telegram_id: int, who: Actor, level: str | None = None
) -> str | None:
    if level is not None and level not in LEVELS:
        raise ValueError
    stmt = select(Customer).where(Customer.shop_id == shop_id, Customer.telegram_id == telegram_id)
    c = await db.scalar(stmt.with_for_update().execution_options(populate_existing=True) if level else stmt)
    if c is None:
        return None
    if level and c.risk != level:
        old = c.risk
        c.risk = level
        await record(
            db,
            shop_id=shop_id,
            actor=who,
            action="customer.risk",
            entity="customer",
            entity_id=c.id,
            before={"risk": old},
            after={"risk": level},
        )
    return c.risk
