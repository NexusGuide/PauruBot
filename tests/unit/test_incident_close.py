from paurubot.core.incidents import board
from paurubot.core.resolve_incident import resolve
from paurubot.db.base import utcnow
from paurubot.db.models import Ticket
from tests.unit.test_incidents import make_reports


async def test_close(session):  # type: ignore[no-untyped-def]
    shop = await make_reports(session)
    group, other = await board(session, shop.id)
    key = group.tickets[0]
    ids, token = await resolve(session, shop.id, key)
    assert ids == group.tickets
    row = await session.get(Ticket, key)
    row.updated_at = utcnow()
    await session.flush()
    assert await resolve(session, shop.id, key, token) == ([], "")
    _, token = await resolve(session, shop.id, key)
    assert await resolve(session, shop.id, key, token) == (ids, "")
    assert await board(session, shop.id) == [other]
