"""Close with a public final response and one customer notification."""

from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.audit.log import Actor, record
from paurubot.core import tickets
from paurubot.db.models import Customer, Shop, Ticket, TicketStatus
from paurubot.i18n import Texts
from paurubot.worker import queue


async def resolve(
    session: AsyncSession,
    shop_id: int,
    ticket_id: int,
    actor: Actor,
    *,
    duplicate_of: int | None = None,
    reason: str | None = None,
) -> None:
    if (duplicate_of is None) == (reason is None):
        raise tickets.TicketError("ticket_decision_invalid")
    if duplicate_of is not None and (duplicate_of == ticket_id or not 0 < duplicate_of < 2**63):
        raise tickets.TicketError("ticket_duplicate_invalid")
    if reason is not None and not 1 <= len(reason.strip()) <= 1000:
        raise tickets.TicketError("ticket_decision_invalid")
    ids = [ticket_id] if duplicate_of is None else [ticket_id, duplicate_of]
    # Acquire both locks in ID order even for reciprocal requests.
    rows = await session.scalars(
        select(Ticket)
        .where(Ticket.shop_id == shop_id, Ticket.id.in_(ids))
        .order_by(Ticket.id)
        .with_for_update()
        .execution_options(populate_existing=True)
    )
    found = {row.id: row for row in rows}
    ticket = found.get(ticket_id)
    if ticket is None:
        raise tickets.TicketError("ticket_not_found")
    if ticket.status == TicketStatus.CLOSED:
        raise tickets.TicketError("ticket_closed")
    customer = await session.get(Customer, ticket.customer_id)
    shop = await session.get(Shop, shop_id)
    if not customer or customer.shop_id != shop_id or not shop:
        raise tickets.TicketError("ticket_not_found")
    t = Texts(customer.locale or shop.default_locale)
    if duplicate_of is not None:
        original = found.get(duplicate_of)
        if (
            not original
            or original.customer_id != ticket.customer_id
            or original.status == TicketStatus.CLOSED
        ):
            raise tickets.TicketError("ticket_duplicate_invalid")
        text = t("ticket_duplicate_final", id=duplicate_of)
    else:
        text = t("ticket_reject_final", reason=(reason or "").strip())
    message = await tickets.add_message(session, ticket, author_type="staff", author_id=actor.id, text=text)
    await tickets.close(session, ticket)
    await record(
        session,
        shop_id=shop_id,
        actor=actor,
        action="ticket.duplicate" if duplicate_of else "ticket.reject",
        entity="ticket",
        entity_id=ticket.id,
        after={"message_id": message.id, "duplicate_of": duplicate_of},
    )
    await queue.enqueue(
        session,
        "notify",
        "ticket_closed",
        {
            "ticket_id": ticket.id,
            "customer_id": customer.id,
            "subject": ticket.subject,
            "decision_message_id": message.id,
        },
        shop_id=shop_id,
        dedupe_key=f"ticket:decision:{message.id}",
    )
