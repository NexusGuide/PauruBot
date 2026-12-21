from types import SimpleNamespace
from unittest.mock import AsyncMock

from paurubot.bot.reservations.reminder import handle_reminder
from paurubot.bot.reservations.reminders import handle_reminders
from tests.unit.test_reservations import sample


async def test_reminders(session, monkeypatch):  # type: ignore[no-untyped-def]
    c, o = await sample(session, monkeypatch)
    m = AsyncMock()
    await handle_reminder(m, SimpleNamespace(args=str(o.id)), session, str, c)
    await handle_reminders(m, SimpleNamespace(args=None), session, str, c)
    assert f"#{o.id}" in m.answer.await_args.args[0]
