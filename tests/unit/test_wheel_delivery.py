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
    order = await wheel_delivery.claim(session, c, result.spin_id, s.id)
    assert order and order.amount == 0 and order.params[key] == 5
    assert not await wheel_delivery.claim(session, c, result.spin_id, s.id)
