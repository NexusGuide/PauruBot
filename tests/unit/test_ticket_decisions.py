from typing import Any

import pytest

from paurubot.audit.log import Actor
from paurubot.core import tickets
from paurubot.core.ticket_decisions import resolve
from paurubot.db.models import TicketStatus
from tests import factories


async def test_decisions(session: Any) -> None:
    shop = await factories.shop(session)
    customer = await factories.customer(session, shop)
    other = await factories.customer(session, shop)
    one = await tickets.open_ticket(session, customer, "one")
    two = await tickets.open_ticket(session, customer, "two")
    three = await tickets.open_ticket(session, other, "three")
    actor = Actor.system()
    for target in (one.id, three.id, 999999):
        with pytest.raises(tickets.TicketError, match="ticket_duplicate_invalid"):
            await resolve(session, shop.id, one.id, actor, duplicate_of=target)
    await resolve(session, shop.id, one.id, actor, duplicate_of=two.id)
    assert one.status == TicketStatus.CLOSED
    assert two.status == TicketStatus.OPEN
    assert str(two.id) in (await tickets.messages(session, one.id))[0].text
    with pytest.raises(tickets.TicketError, match="ticket_duplicate_invalid"):
        await resolve(session, shop.id, two.id, actor, duplicate_of=one.id)
    with pytest.raises(tickets.TicketError, match="ticket_decision_invalid"):
        await resolve(session, shop.id, two.id, actor, reason="  ")
    await resolve(session, shop.id, two.id, actor, reason="No invoice")
    assert "No invoice" in (await tickets.messages(session, two.id))[0].text
    with pytest.raises(tickets.TicketError, match="ticket_closed"):
        await resolve(session, shop.id, two.id, actor, reason="again")
