from datetime import timedelta
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest

from paurubot.core import pauses, settings
from paurubot.db.base import utcnow
from paurubot.db.models import PanelKind, Service, ServiceStatus
from tests import factories


@pytest.mark.parametrize("early", [True, False])
@pytest.mark.parametrize(
    "kind", [PanelKind.MARZBAN, PanelKind.PASARGUARD, PanelKind.MARZNESHIN, PanelKind.REMNAWAVE]
)
async def test_cycle(session, monkeypatch, early, kind):
    now = utcnow()
    monkeypatch.setattr(pauses, "utcnow", lambda: now)
    shop = await factories.shop(session)
    panel = await factories.panel(session, shop, kind)
    c = await factories.customer(session, shop)
    s = Service(
        shop_id=shop.id,
        customer_id=c.id,
        panel_id=panel.id,
        panel_username="hold",
        status=ServiceStatus.ACTIVE,
        expire_at=utcnow() + timedelta(days=5),
    )
    session.add(s)
    await session.flush()
    assert not await pauses.request(session, c, s.id)
    await settings.set_many(session, shop.id, {"pause_enabled": True})
    assert not await pauses.request(session, await factories.customer(session, shop), s.id)
    assert await pauses.request(session, c, s.id)
    remote = SimpleNamespace(status="active", limits_known=True, expire_at=s.expire_at)
    driver = AsyncMock()
    driver.get_user.return_value = remote

    async def update(ref, enabled, expire_at=None):
        remote.status = "active" if enabled else "disabled"
        remote.expire_at = expire_at or remote.expire_at
        return remote

    driver.update_user.side_effect = update
    monkeypatch.setattr(pauses.lifecycle, "driver_for", AsyncMock(return_value=driver))
    await pauses.process(session, s)
    await session.flush()
    await pauses.process(session, s)
    await session.flush()
    assert s.disabled_reason == "vacation"
    if early:
        # Exercise the one-second boundary deterministically.
        now += timedelta(seconds=1)
        assert await pauses.resume(session, c, s.id)
    target = s.pause_state["until"] + s.pause_state["remaining"]
    tomorrow = utcnow() + timedelta(days=1)
    monkeypatch.setattr(pauses, "utcnow", lambda: tomorrow)
    await pauses.process(session, s)
    await session.flush()
    assert s.pause_state["owner"] == c.id and len(s.pause_state["history"]) == 1
    assert s.status == ServiceStatus.ACTIVE and int(s.expire_at.timestamp()) == target
    assert not await pauses.request(session, c, s.id)
    await settings.set_many(session, shop.id, {"pause_count": 2})
    assert await pauses.request(session, c, s.id)
    assert s.pause_state["count"] == 2


def test_pause_days():
    settings._check("pause_days", 90)
    with pytest.raises(settings.SettingError):
        settings._check("pause_days", 91)


def test_pause_count():
    settings._check("pause_count", 10)
    with pytest.raises(settings.SettingError):
        settings._check("pause_count", 11)


def test_pause_min_days():
    settings._check("pause_min_days", 30)
    with pytest.raises(settings.SettingError):
        settings._check("pause_min_days", 31)


def test_pause_plans():
    settings._check("pause_plans", [1, 2])
    with pytest.raises(settings.SettingError):
        settings._check("pause_plans", [True])


async def test_staff_hold_separate_from_customer_allowance(session):
    shop = await factories.shop(session)
    panel = await factories.panel(session, shop, PanelKind.MARZNESHIN)
    c = await factories.customer(session, shop)
    s = Service(
        shop_id=shop.id,
        customer_id=c.id,
        panel_id=panel.id,
        panel_username="review",
        status=ServiceStatus.ACTIVE,
        expire_at=utcnow() + timedelta(days=5),
    )
    session.add(s)
    await session.flush()
    assert not await pauses.request(session, c, s.id, 2, "   ")
    assert not await pauses.request(session, c, s.id, 2)
    assert await pauses.request(session, c, s.id, 2, "support request")
    assert s.pause_state["count"] == 0 and s.pause_state["reason"] == "support request"
    s.disabled_reason = "vacation"
    s.pause_state = {**s.pause_state, "held": True}
    await session.flush()
    assert not await pauses.resume(session, c, s.id)
    assert await pauses.resume(session, c, s.id, staff=True)
