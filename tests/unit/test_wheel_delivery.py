from datetime import timedelta

import pytest

from paurubot.core import growth, wheel_delivery
from paurubot.db.base import utcnow
from paurubot.db.models import Service, ServiceStatus
from tests import factories


@pytest.mark.parametrize("kind,key", [("volume", "extra_gb"), ("days", "extra_days")])
async def test_award(session, kind, key):
    shop = await factories.shop(session)
    c = await factories.customer(session, shop)
    other = await factories.customer(session, shop)
    panel = await factories.panel(session, shop)
    s = Service(
        shop_id=shop.id,
        customer_id=c.id,
        panel_id=panel.id,
        panel_username="winner",
        status=ServiceStatus.ACTIVE,
        data_limit=10**10,
        expire_at=utcnow() + timedelta(days=3),
    )
    session.add(s)
    await session.flush()
    cfg = {
        "wheel_enabled": True,
        "wheel_buyers_only": False,
        "wheel_prizes": [
            {"kind": kind, "label": "win", "weight": 1, "value": 5},
            {"kind": "nothing", "label": "-", "weight": 0},
        ],
    }
    result = await growth.spin(session, c, cfg)
    assert not await wheel_delivery.claim(session, other, result.spin_id, s.id)
    assert await wheel_delivery.targets(session, c, result.spin_id) == [s.id]
    assert not await wheel_delivery.targets(session, other, result.spin_id)
    order = await wheel_delivery.claim(session, c, result.spin_id, s.id)
    assert order and order.amount == 0 and order.params[key] == 5
    assert await wheel_delivery.stats(session, shop.id) == [(kind, "paid", 1, 5)]
    assert not await wheel_delivery.stats(session, shop.id + 1)
    assert (await wheel_delivery.history(session, c))[0].delivery["order_id"] == order.id
    assert not await wheel_delivery.history(session, other)
    assert not await wheel_delivery.claim(session, c, result.spin_id, s.id)


async def test_new_service(session):
    from paurubot.db.models import Order, WheelSpin

    shop = await factories.shop(session)
    c = await factories.customer(session, shop)
    panel = await factories.panel(session, shop)
    cfg = {
        "wheel_enabled": True,
        "wheel_service_panel": panel.id + 1,
        "wheel_service_days": 8,
        "wheel_prizes": [
            {"kind": "service", "label": "win", "weight": 1, "value": 3},
            {"kind": "nothing", "label": "-", "weight": 0},
        ],
    }
    with pytest.raises(growth.GrowthError):
        await growth.spin(session, c, cfg)
    cfg["wheel_service_panel"] = panel.id
    result = await growth.spin(session, c, cfg)
    win = await session.get(WheelSpin, result.spin_id)
    order = await session.get(Order, win.delivery["order_id"])
    assert order.params["custom"] == {"gb": 3, "days": 8} and order.amount == 0


@pytest.mark.parametrize("kind", ["volume", "days", "service"])
def test_staff_input(kind):
    from paurubot.bot.routers.admin_growth import parse_prize

    assert parse_prize(f"gift | {kind} | 2 | 5")["value"] == 2
    assert not parse_prize(f"gift | {kind} | 0 | 5")


async def test_expired(session, monkeypatch):
    from paurubot.db.models import WheelSpin

    shop = await factories.shop(session)
    c = await factories.customer(session, shop)
    result = await growth.spin(
        session,
        c,
        {
            "wheel_enabled": True,
            "wheel_claim_hours": 2,
            "wheel_prizes": [
                {"kind": "days", "label": "win", "weight": 1, "value": 2},
                {"kind": "nothing", "label": "-", "weight": 0},
            ],
        },
    )
    win = await session.get(WheelSpin, result.spin_id)
    assert not wheel_delivery.expired(win)
    monkeypatch.setattr(wheel_delivery, "utcnow", lambda: win.created_at + timedelta(hours=2))
    assert wheel_delivery.expired(win)
