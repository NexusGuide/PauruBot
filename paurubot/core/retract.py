from datetime import timedelta

from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.base import utcnow
from paurubot.db.models import Ticket, TicketMessage, TicketStatus


async def retract(
    db: AsyncSession, shop_id: int, key: int, staff_id: int | None, *, expected: int | None = None
) -> int | None:
    if staff_id is None:
        return None
    ticket = await db.scalar(
        select(Ticket)
        .where(
            Ticket.id == key,
            Ticket.shop_id == shop_id,
            Ticket.source.in_(["bot", "report"]),
            Ticket.status == TicketStatus.ANSWERED,
        )
        .with_for_update()
        .execution_options(populate_existing=True)
    )
    if not ticket:
        return None
    public = (
        select(TicketMessage)
        .where(TicketMessage.ticket_id == key, TicketMessage.is_internal.is_(False))
        .order_by(TicketMessage.id.desc())
    )
    msg = await db.scalar(public.limit(1))
    now = utcnow()
    if (
        not msg
        or (expected is not None and expected != msg.id)
        or msg.author_type != "staff"
        or msg.author_id != staff_id
        or msg.created_at < now - timedelta(minutes=5)
    ):
        return None
    msg.is_internal = True
    previous = public.where(TicketMessage.id < msg.id)
    last = await db.scalar(previous.limit(1))
    answer = await db.scalar(previous.where(TicketMessage.author_type == "staff").limit(1))
    ticket.last_staff_at = answer.created_at if answer else None
    ticket.status = TicketStatus.ANSWERED if last and last.author_type == "staff" else TicketStatus.OPEN
    ticket.updated_at = now
    await db.flush()
    return msg.id
