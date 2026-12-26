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
        settings._check("ticket_file_mb", 21)
    settings._check("ticket_file_mb", 20)
    await tickets.check_submission(session, person, {"ticket_file_mb": 20}, size=20 * 1024**2)
    with pytest.raises(tickets.TicketError, match="ticket_file_too_large"):
        await tickets.check_submission(session, person, {"ticket_file_mb": 20}, size=20 * 1024**2 + 1)


async def test_reopen_window(session: Any) -> None:
    from datetime import timedelta

    shop = await factories.shop(session)
    person = await factories.customer(session, shop)
    first = await tickets.open_ticket(session, person, "One")
    await tickets.close(session, first)
    with pytest.raises(tickets.TicketError, match="ticket_closed"):
        await tickets.prepare_reply(session, first, {})
    cfg = {"ticket_reopen_days": 1, "ticket_open_limit": 1}
    second = await tickets.open_ticket(session, person, "Two")
    with pytest.raises(tickets.TicketError, match="ticket_limit"):
        await tickets.prepare_reply(session, first, cfg)
    await tickets.close(session, second)
    await tickets.prepare_reply(session, first, cfg)
    assert first.closed_at is None
    assert second.closed_at
    second.closed_at -= timedelta(days=2)
    await tickets.close(session, second)
    assert not tickets.can_reopen(second, cfg)


def test_ticket_length_boundaries() -> None:
    for n in (100, 3500):
        settings._check("ticket_body_max", n)
    for n in (99, 3501):
        with pytest.raises(settings.SettingError):
            settings._check("ticket_body_max", n)
