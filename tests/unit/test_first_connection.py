from unittest.mock import AsyncMock

import pytest

from paurubot.db.base import utcnow
from paurubot.db.models import Service, ServiceStatus
from paurubot.panels import PanelUser
from paurubot.provisioning import sync
from paurubot.provisioning.lifecycle import apply_panel_user


@pytest.mark.parametrize("online", [True, False])
async def test_first_traffic(monkeypatch, online):  # type: ignore[no-untyped-def]
    monkeypatch.setattr(sync.shop_settings, "load", AsyncMock(return_value={}))
    monkeypatch.setattr(sync.orders, "has_queued", AsyncMock(return_value=False))
    enqueue = AsyncMock()
    monkeypatch.setattr(sync.queue, "enqueue", enqueue)
    row = Service(id=1, shop_id=1, status=ServiceStatus.ON_HOLD, alerts_sent={})
    apply_panel_user(row, PanelUser("user"))
    assert await sync.evaluate_alerts(object(), row, ServiceStatus.ON_HOLD) == []
    apply_panel_user(
        row, PanelUser("user", used_bytes=0 if online else 123, online_at=utcnow() if online else None)
    )
    assert await sync.evaluate_alerts(object(), row, ServiceStatus.ACTIVE) == ["connected"]
    assert await sync.evaluate_alerts(object(), row, ServiceStatus.ACTIVE) == []
    enqueue.assert_awaited_once()
    other = Service(id=2, shop_id=1, status=ServiceStatus.ACTIVE, alerts_sent={})
    apply_panel_user(other, PanelUser("other", used_bytes=123))
    assert await sync.evaluate_alerts(object(), other, ServiceStatus.ACTIVE) == []
