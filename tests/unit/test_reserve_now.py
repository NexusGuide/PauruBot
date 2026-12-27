from paurubot.bot.reservations.activate import activate
from tests import factories
from tests.unit.test_reservations import sample


async def test_advance(session, monkeypatch):  # type: ignore[no-untyped-def]
    c, o = await sample(session, monkeypatch)
    other = await factories.customer(session, await factories.shop(session))
    assert not await activate(session, other, o.id)
    assert await activate(session, c, o.id)
    assert not await activate(session, c, o.id)
