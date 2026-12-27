from paurubot.core import club, growth
from tests import factories


async def test_points_slice(session):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    c = await factories.customer(session, shop)
    cfg = {
        "wheel_enabled": True,
        "wheel_prizes": [
            {"label": "gift", "kind": "points", "value": 25, "weight": 1},
            {"label": "x", "kind": "nothing", "weight": 0},
        ],
    }
    await growth.spin(session, c, cfg)
    assert c.club_points == 25
    assert (await club.history(session, c))[0].delta == 25
