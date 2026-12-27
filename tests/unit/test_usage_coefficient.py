"""Usage coefficient: counted traffic is the panel's usage times the shop's multiplier."""

from __future__ import annotations

from paurubot.core.settings import usage_coefficient
from paurubot.db.models import Service
from paurubot.db.models.enums import ServiceStatus
from paurubot.panels.base import PanelUser
from paurubot.provisioning.lifecycle import apply_panel_user


def test_coefficient_is_clamped_and_tolerates_junk() -> None:
    assert usage_coefficient({"usage_coefficient": 1.2}) == 1.2
    assert usage_coefficient({"usage_coefficient": 0}) == 0.1
    assert usage_coefficient({"usage_coefficient": 99}) == 10.0
    assert usage_coefficient({"usage_coefficient": "nope"}) == 1.0
    assert usage_coefficient({}) == 1.0


def test_counted_usage_turns_a_service_limited() -> None:
    service = Service(
        shop_id=1,
        customer_id=1,
        panel_id=1,
        panel_username="user",
        status=ServiceStatus.ACTIVE,
        data_limit=100,
        used_bytes=0,
    )
    info = PanelUser(username="user", status="active", used_bytes=60, data_limit=100, usage_known=True)
    apply_panel_user(service, info, coefficient=2.0)
    assert service.used_bytes == 120
    assert service.status == ServiceStatus.LIMITED

    plain = Service(
        shop_id=1,
        customer_id=1,
        panel_id=1,
        panel_username="user",
        status=ServiceStatus.ACTIVE,
        data_limit=100,
        used_bytes=0,
    )
    apply_panel_user(plain, info)
    assert plain.used_bytes == 60
    assert plain.status == ServiceStatus.ACTIVE
