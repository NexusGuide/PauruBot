from hashlib import sha256

from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core import tickets
from paurubot.core.incidents import board
from paurubot.db.models import Service, Ticket


async def resolve(db: AsyncSession, shop_id: int, key: int, confirm: str = "") -> tuple[list[int], str]:
    async def members() -> list[int]:
        return next((g.tickets for g in await board(db, shop_id) if g.tickets[0] == key), [])

    ids = await members()
    if not ids or len(ids) > 100:
        return [], ""
    stmt = (
        select(Ticket)
        .join(Service, Service.id == Ticket.service_id)
        .where(Ticket.shop_id == shop_id, Ticket.id.in_(ids))
        .order_by(Ticket.id)
        .execution_options(populate_existing=True)
    )
    rows = (await db.scalars(stmt.with_for_update() if confirm else stmt)).all()
    if len(rows) != len(ids) or (confirm and await members() != ids):
        return [], ""
    version = sha256(repr([(r.id, r.updated_at) for r in rows]).encode()).hexdigest()[:12]
    if not confirm:
        return ids, version
    if confirm != version:
        return [], ""
    for row in rows:
        await tickets.close(db, row)
    return ids, ""
