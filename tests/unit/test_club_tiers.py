from paurubot.core import club, settings
from tests import factories


async def test_points_tier(session):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    c = await factories.customer(session, shop)
    await settings.set_many(
        session,
        shop.id,
        {
            "club_tiers": True,
            "loyalty_enabled": True,
            "loyalty_tiers": [{"title": "gold", "min_spent": 10, "percent": 5}],
        },
    )
    await club.post(session, c, 12, "a", "gift")
    assert c.tier_percent == 5 and c.total_spent == 0
    await club.post(session, c, -3, "b", "correction")
    assert c.tier_percent == 0
