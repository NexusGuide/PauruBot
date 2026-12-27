from paurubot.core import growth
from tests import factories


async def test_bonus(session, monkeypatch):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    c = await factories.customer(session, shop)
    cfg = {
        "wheel_enabled": True,
        "wheel_prizes": [
            {"label": "gift", "kind": "respin", "value": 50, "weight": 1},
            {"label": "x", "kind": "nothing", "weight": 60},
        ],
    }
    monkeypatch.setattr(growth._random, "uniform", lambda a, b: 0.2)
    await growth.spin(session, c, cfg)
    assert c.bonus_spins == 50
    cfg["wheel_min_balance"] = 1000
    cfg["wheel_buyers_only"] = True
    await growth.spin(session, c, cfg)
    assert c.bonus_spins == 50
    monkeypatch.setattr(growth._random, "uniform", lambda a, b: 5)
    await growth.spin(session, c, cfg)
    assert c.bonus_spins == 49

    import pytest

    c.bonus_spins = 0
    await session.flush()
    with pytest.raises(growth.GrowthError, match="wheel_balance_low"):
        await growth.spin(session, c, cfg)
