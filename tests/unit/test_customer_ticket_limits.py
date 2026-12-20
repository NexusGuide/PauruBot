from typing import Any

import pytest

from paurubot.core import settings, tickets
from tests import factories


async def test_ticket_controls(session: Any) -> None:
    shop = await factories.shop(session)
    person = await factories.customer(session, shop)
    other = await factories.customer(session, shop)
    ticket = await tickets.open_ticket(session, person, "Hello")
    await tickets.add_message(session, ticket, author_type="customer", author_id=person.id, text="question")
    with pytest.raises(tickets.TicketError, match="ticket_limit"):
        await tickets.open_ticket(session, person, "Second", open_limit=1)
    cfg = {"ticket_message_limit": 1, "ticket_window_minutes": 10}
    with pytest.raises(tickets.TicketError, match="ticket_rate_limited"):
        await tickets.check_submission(session, person, cfg)
    await tickets.check_submission(session, other, cfg)
    await tickets.check_submission(session, person, {"ticket_intake": False})
    with pytest.raises(tickets.TicketError, match="ticket_intake_paused"):
        await tickets.check_submission(session, person, {"ticket_intake": False}, opening=True)
    with pytest.raises(tickets.TicketError, match="ticket_body_long"):
        await tickets.check_submission(session, person, {"ticket_body_max": 100}, text="x" * 101)
    with pytest.raises(tickets.TicketError, match="ticket_files_disabled"):
        await tickets.check_submission(session, person, {"ticket_files_enabled": False}, size=10)
    with pytest.raises(tickets.TicketError, match="ticket_file_too_large"):
        await tickets.check_submission(session, person, {"ticket_file_mb": 1}, size=1048577)
    with pytest.raises(settings.SettingError):
        settings._check("ticket_file_mb", 5)
