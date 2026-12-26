from datetime import timedelta

from paurubot.core import tickets
from paurubot.core.retract import retract
from paurubot.db.models import Ticket, TicketStatus
from tests import factories


async def test_retract(session):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    c = await factories.customer(session, shop)
    ticket = Ticket(shop_id=shop.id, customer_id=c.id, subject="help")
    session.add(ticket)
    await session.flush()
    row = await tickets.add_message(session, ticket, author_type="staff", author_id=4, text="reply")
    assert await retract(session, shop.id, ticket.id, 4, expected=row.id + 1) is None
    assert await retract(session, shop.id, ticket.id, 5) is None
    assert await retract(session, shop.id + 1, ticket.id, 4) is None
    assert await retract(session, shop.id, ticket.id, 4) == row.id
    assert row.is_internal and ticket.status == TicketStatus.OPEN and ticket.last_staff_at is None
    row = await tickets.add_message(session, ticket, author_type="staff", author_id=4, text="old")
    row.created_at -= timedelta(minutes=6)
    await session.flush()
    assert await retract(session, shop.id, ticket.id, 4) is None
