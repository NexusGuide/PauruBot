"""Threshold projection and worker concordance. No external providers are contacted."""

from __future__ import annotations

import json
from datetime import UTC, datetime, timedelta
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest

from paurubot.core import alert_policy, settings
from paurubot.db.models import ServiceStatus
from paurubot.provisioning import sync

CASES = json.loads((Path(__file__).parents[1] / "fixtures" / "alert_policy_cases.json").read_text())
NOW = datetime(2026, 10, 18, tzinfo=UTC)


def test_projection_is_only_two_non_secret_thresholds_without_mutating_cfg():
    cfg = settings.defaults()
    cfg.update(zarinpal_merchant="SYNTHETIC-SECRET", warn_days=4, warn_remaining_percent=30)
    original = dict(cfg)
    assert alert_policy.service_alert_policy(cfg) == {
        "warn_days": 4,
        "warn_remaining_percent": 30,
        "warn_remaining_gb": 0,
        "warn_time_percent": 0,
    }
    assert cfg == original
    assert "SYNTHETIC-SECRET" not in json.dumps(alert_policy.service_alert_policy(cfg))


@pytest.mark.parametrize(
    "percent,days,expected",
    [
        (
            10,
            2,
            {"warn_remaining_percent": 10, "warn_remaining_gb": 0, "warn_days": 2, "warn_time_percent": 0},
        ),
        (
            None,
            None,
            {"warn_remaining_percent": 0, "warn_remaining_gb": 0, "warn_days": 0, "warn_time_percent": 0},
        ),
        (0, 0, {"warn_remaining_percent": 0, "warn_remaining_gb": 0, "warn_days": 0, "warn_time_percent": 0}),
        (
            -1,
            -2,
            {"warn_remaining_percent": -1, "warn_remaining_gb": 0, "warn_days": -2, "warn_time_percent": 0},
        ),
        (
            120,
            40,
            {"warn_remaining_percent": 120, "warn_remaining_gb": 0, "warn_days": 40, "warn_time_percent": 0},
        ),
        (
            "10",
            "2",
            {"warn_remaining_percent": 10, "warn_remaining_gb": 0, "warn_days": 2, "warn_time_percent": 0},
        ),
    ],
)
def test_projection_preserves_existing_integer_semantics(percent, days, expected):
    assert (
        alert_policy.service_alert_policy({"warn_remaining_percent": percent, "warn_days": days}) == expected
    )


class FixedDatetime(datetime):
    @classmethod
    def now(cls, tz=None):
        return NOW


@pytest.mark.asyncio
@pytest.mark.parametrize("case", CASES, ids=lambda c: c["name"])
async def test_worker_uses_the_same_threshold_cases_as_the_miniapp(monkeypatch, case):
    monkeypatch.setattr(sync, "datetime", FixedDatetime)
    monkeypatch.setattr(sync.shop_settings, "load", AsyncMock(return_value=case["policy"]))
    monkeypatch.setattr(sync.orders, "has_queued", AsyncMock(return_value=False))
    monkeypatch.setattr(sync.orders, "release_queued", AsyncMock(return_value=False))
    enqueue = AsyncMock()
    monkeypatch.setattr(sync.queue, "enqueue", enqueue)
    service = SimpleNamespace(
        id=7,
        shop_id=42,
        status=ServiceStatus(case["status"]),
        data_limit=case["data_limit"],
        used_bytes=case["data_limit"] - case["remaining"],
        alerts_sent={},
        expire_at=NOW + timedelta(seconds=case["seconds"]) if case["seconds"] is not None else None,
    )
    result = await sync.evaluate_alerts(object(), service, ServiceStatus.ACTIVE)
    assert ("low_volume" in result) == case["low_volume"]
    assert ("expiring" in result) == case["expiring"]
    for call in enqueue.await_args_list:
        assert call.kwargs["shop_id"] == 42
        assert call.args[3]["service_id"] == 7
    if "expiring" in result:
        payload = next(c.args[3] for c in enqueue.await_args_list if c.args[3]["alert"] == "expiring")
        assert payload["days"] == max(1, (case["seconds"] + 86399) // 86400)


@pytest.mark.asyncio
async def test_already_queued_renewal_still_suppresses_service_alerts(monkeypatch):
    monkeypatch.setattr(
        sync.shop_settings,
        "load",
        AsyncMock(return_value={"warn_days": "broken-unused", "warn_remaining_percent": "broken-unused"}),
    )
    monkeypatch.setattr(sync.orders, "has_queued", AsyncMock(return_value=True))
    refresh = AsyncMock()
    monkeypatch.setattr(sync.orders, "refresh_expiry_jobs", refresh)
    enqueue = AsyncMock()
    monkeypatch.setattr(sync.queue, "enqueue", enqueue)
    service = SimpleNamespace(
        id=7, shop_id=42, status=ServiceStatus.ACTIVE, expire_at=NOW + timedelta(seconds=1), alerts_sent={}
    )
    session = object()
    assert await sync.evaluate_alerts(session, service, ServiceStatus.ACTIVE) == []
    refresh.assert_awaited_once_with(session, service)
    enqueue.assert_not_awaited()


@pytest.mark.asyncio
@pytest.mark.parametrize("released", [True, False])
async def test_lapsed_service_keeps_release_and_terminal_alert_paths_ahead_of_unused_policy(
    monkeypatch, released
):
    monkeypatch.setattr(
        sync.shop_settings,
        "load",
        AsyncMock(return_value={"warn_days": "broken-unused", "warn_remaining_percent": "broken-unused"}),
    )
    release = AsyncMock(return_value=released)
    monkeypatch.setattr(sync.orders, "release_queued", release)
    monkeypatch.setattr(sync.orders, "has_queued", AsyncMock(return_value=False))
    enqueue = AsyncMock()
    monkeypatch.setattr(sync.queue, "enqueue", enqueue)
    service = SimpleNamespace(
        id=7, shop_id=42, status=ServiceStatus.EXPIRED, expire_at=NOW - timedelta(days=1), alerts_sent={}
    )
    result = await sync.evaluate_alerts(object(), service, ServiceStatus.ACTIVE)
    release.assert_awaited_once()
    assert result == ([] if released else ["expired"])
    if released:
        enqueue.assert_not_awaited()
    else:
        enqueue.assert_awaited_once()


@pytest.mark.asyncio
@pytest.mark.parametrize(
    "limit,expires,cfg,expected",
    [
        (0, False, {"warn_remaining_percent": "unused-bad", "warn_days": "unused-bad"}, []),
        (100, False, {"warn_remaining_percent": 10, "warn_days": "unused-bad"}, []),
        (0, True, {"warn_remaining_percent": "unused-bad", "warn_days": 2}, ["expiring"]),
    ],
)
async def test_worker_keeps_original_lazy_setting_reads(monkeypatch, limit, expires, cfg, expected):
    monkeypatch.setattr(sync, "datetime", FixedDatetime)
    monkeypatch.setattr(sync.shop_settings, "load", AsyncMock(return_value=cfg))
    monkeypatch.setattr(sync.orders, "has_queued", AsyncMock(return_value=False))
    monkeypatch.setattr(sync.queue, "enqueue", AsyncMock())
    service = SimpleNamespace(
        id=7,
        shop_id=42,
        status=ServiceStatus.ACTIVE,
        data_limit=limit,
        used_bytes=0,
        expire_at=NOW + timedelta(seconds=1) if expires else None,
        alerts_sent={},
    )
    assert await sync.evaluate_alerts(object(), service, ServiceStatus.ACTIVE) == expected


@pytest.mark.parametrize(
    "hour,start,end,wait_hours",
    [
        (3, 0, 8, 5),  # inside 00–08: sent at 08:00
        (9, 0, 8, None),  # outside
        (23, 22, 7, 8),  # a window over midnight
        (6, 22, 7, 1),
        (12, 22, 7, None),
        (3, None, 8, None),  # off unless both ends are set
        (3, 5, 5, None),  # an empty window
    ],
)
def test_quiet_hours_hold_customer_alerts_until_morning(hour, start, end, wait_hours):
    from zoneinfo import ZoneInfo

    tz = ZoneInfo("Asia/Tehran")
    now = datetime(2026, 10, 18, hour, 20, tzinfo=tz)
    until = alert_policy.quiet_until(now, {"alerts_quiet_start": start, "alerts_quiet_end": end}, tz)
    if wait_hours is None:
        assert until is None
    else:
        assert until is not None and until.astimezone(tz).hour == end and until.minute == 0
        assert timedelta(hours=wait_hours - 1) < until - now <= timedelta(hours=wait_hours)


@pytest.mark.asyncio
async def test_alerts_inside_quiet_hours_are_queued_for_later(monkeypatch):
    monkeypatch.setattr(sync, "datetime", FixedDatetime)
    policy = {"warn_days": 3, "warn_remaining_percent": 0, "alerts_quiet_start": 0, "alerts_quiet_end": 23}
    monkeypatch.setattr(sync.shop_settings, "load", AsyncMock(return_value=policy))
    monkeypatch.setattr(sync.orders, "has_queued", AsyncMock(return_value=False))
    monkeypatch.setattr(sync.orders, "release_queued", AsyncMock(return_value=False))
    monkeypatch.setattr(sync.alert_policy, "quiet_until", lambda now, cfg, tz: NOW + timedelta(hours=5))
    enqueue = AsyncMock()
    monkeypatch.setattr(sync.queue, "enqueue", enqueue)
    service = SimpleNamespace(
        id=7,
        shop_id=42,
        status=ServiceStatus.ACTIVE,
        data_limit=0,
        used_bytes=0,
        alerts_sent={},
        expire_at=NOW + timedelta(days=1),
    )
    assert await sync.evaluate_alerts(object(), service, ServiceStatus.ACTIVE) == ["expiring"]
    assert enqueue.await_args.kwargs["run_at"] == NOW + timedelta(hours=5)


@pytest.mark.asyncio
@pytest.mark.parametrize(
    "age_hours,used,expected",
    [(30, 0, True), (10, 0, False), (30, 5, False), (24 * 9, 0, False)],
)
async def test_a_service_never_used_gets_one_first_use_nudge(monkeypatch, age_hours, used, expected):
    monkeypatch.setattr(sync, "datetime", FixedDatetime)
    policy = {"warn_days": 0, "warn_remaining_percent": 0, "first_use_nudge_hours": 24}
    monkeypatch.setattr(sync.shop_settings, "load", AsyncMock(return_value=policy))
    monkeypatch.setattr(sync.orders, "has_queued", AsyncMock(return_value=False))
    monkeypatch.setattr(sync.orders, "release_queued", AsyncMock(return_value=False))
    monkeypatch.setattr(sync.queue, "enqueue", AsyncMock())
    service = SimpleNamespace(
        id=7,
        shop_id=42,
        status=ServiceStatus.ACTIVE,
        data_limit=0,
        used_bytes=used,
        alerts_sent={},
        expire_at=None,
        is_trial=False,
        created_at=NOW - timedelta(hours=age_hours),
    )
    result = await sync.evaluate_alerts(object(), service, ServiceStatus.ACTIVE)
    assert ("first_use" in result) == expected
    if expected:  # once only
        assert "first_use" not in await sync.evaluate_alerts(object(), service, ServiceStatus.ACTIVE)


@pytest.mark.asyncio
async def test_low_volume_and_limited_dedupe_keys_include_period(monkeypatch):
    """Renewing to the same data_limit starts a fresh dedupe key so alerts are not suppressed."""
    monkeypatch.setattr(sync, "datetime", FixedDatetime)
    policy = {"warn_days": 0, "warn_remaining_percent": 20, "warn_time_percent": 0}
    monkeypatch.setattr(sync.shop_settings, "load", AsyncMock(return_value=policy))
    monkeypatch.setattr(sync.orders, "has_queued", AsyncMock(return_value=False))
    monkeypatch.setattr(sync.orders, "release_queued", AsyncMock(return_value=False))
    enqueue = AsyncMock()
    monkeypatch.setattr(sync.queue, "enqueue", enqueue)

    s1 = SimpleNamespace(
        id=7,
        shop_id=42,
        status=ServiceStatus.ACTIVE,
        data_limit=100,
        used_bytes=90,
        alerts_sent={},
        expire_at=NOW + timedelta(days=10),
    )
    assert await sync.evaluate_alerts(object(), s1, ServiceStatus.ACTIVE) == ["low_volume"]
    key1 = enqueue.await_args.kwargs["dedupe_key"]

    s2 = SimpleNamespace(
        id=7,
        shop_id=42,
        status=ServiceStatus.ACTIVE,
        data_limit=100,
        used_bytes=90,
        alerts_sent={},
        expire_at=NOW + timedelta(days=40),
    )
    assert await sync.evaluate_alerts(object(), s2, ServiceStatus.ACTIVE) == ["low_volume"]
    key2 = enqueue.await_args.kwargs["dedupe_key"]
    assert key1 != key2


@pytest.mark.asyncio
async def test_warn_time_percent_triggers_expiring_even_when_warn_days_is_zero(monkeypatch):
    monkeypatch.setattr(sync, "datetime", FixedDatetime)
    policy = {"warn_days": 0, "warn_remaining_percent": 0, "warn_time_percent": 20}
    monkeypatch.setattr(sync.shop_settings, "load", AsyncMock(return_value=policy))
    monkeypatch.setattr(sync.orders, "has_queued", AsyncMock(return_value=False))
    monkeypatch.setattr(sync.orders, "release_queued", AsyncMock(return_value=False))
    enqueue = AsyncMock()
    monkeypatch.setattr(sync.queue, "enqueue", enqueue)

    # 30-day plan with 5 days left (16.7% <= 20%) -> expiring
    service_warn = SimpleNamespace(
        id=9,
        shop_id=42,
        status=ServiceStatus.ACTIVE,
        data_limit=0,
        used_bytes=0,
        alerts_sent={},
        plan=SimpleNamespace(days=30),
        expire_at=NOW + timedelta(days=5),
    )
    assert await sync.evaluate_alerts(object(), service_warn, ServiceStatus.ACTIVE) == ["expiring"]

    # 30-day plan with 10 days left (33.3% > 20%) -> no warning
    service_ok = SimpleNamespace(
        id=10,
        shop_id=42,
        status=ServiceStatus.ACTIVE,
        data_limit=0,
        used_bytes=0,
        alerts_sent={},
        plan=SimpleNamespace(days=30),
        expire_at=NOW + timedelta(days=10),
    )
    assert await sync.evaluate_alerts(object(), service_ok, ServiceStatus.ACTIVE) == []
