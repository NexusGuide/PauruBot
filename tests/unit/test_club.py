from paurubot.core.club import history, post
from tests import factories


async def test_points(session):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    a = await factories.customer(session, shop)
    b = await factories.customer(session, shop)
    assert await post(session, a, 20, "one", "gift")
    assert not await post(session, a, 20, "one", "gift")
    assert await post(session, a, -3, "two", "correction")
    assert [(r.delta, r.balance) for r in await history(session, a)] == [(-3, 17), (20, 20)]
    assert not await history(session, b)
