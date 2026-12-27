"""Run offline against the compiled development extension, with no panel, DB or Telegram calls."""

from datetime import UTC, datetime, timedelta
from itertools import product
from types import SimpleNamespace
from typing import Any
from unittest.mock import patch

from paurubot import _pauru
from paurubot.core import alert_policy as alerts
from paurubot.core import pricing
from paurubot.db.models import DiscountKind, OrderKind
from paurubot.provisioning import renewal_policy as renewal
from paurubot.provisioning import renewal_state


def cases() -> list[Any]:
    out: list[Any] = []
    now = datetime(2026, 1, 1, tzinfo=UTC)
    for price, pct, kind, cap in product(
        (0, 1, 49, 50, 99, 100, 150, 250, 301, 500, 700, 10999, 123456789, 10**12),
        (-1, 0, 1, 5, 25, 50, 75, 99, 100, 101),
        DiscountKind,
        (None, 0, 51, 100000),
    ):
        code = SimpleNamespace(kind=kind, value=pct, max_discount=cap)
        out.append(pricing.code_discount_amount(code, price))
        out.append(pricing._after_percent(price, pct))
    for limit, used, pct, gib in product(
        (0, 100, 2**31, 2**63 - 1), (0, 89, 90, 100, 101, 2**30), (0, 10, 100), (0, 1)
    ):
        out.append(alerts.is_low_volume(limit, used, pct, warn_gb=gib))
    for seconds, days, total, pct in product((-1, 0, 1, 86400, 86401), (0, 1), (None, 0, 864000), (0, 10)):
        out.append(alerts.is_expiring(seconds, days, total_seconds=total, warn_time_pct=pct))
    for hour, start, end in product(range(24), (0, 8, 22), (0, 7, 20, 22)):
        out.append(
            alerts.quiet_until(
                now.replace(hour=hour, minute=12), {"alerts_quiet_start": start, "alerts_quiet_end": end}, UTC
            )
        )
    for kind, mode, queued, lapsed, carry in product(
        (OrderKind.RENEW, OrderKind.UPGRADE, OrderKind.EXTRA_VOLUME, OrderKind.EXTRA_DAYS),
        (*renewal.RENEW_MODES, "unknown"),
        (True, False),
        (True, False),
        (True, False),
    ):
        policy = renewal.policy_for(kind, mode, queued=queued, lapsed=lapsed, carry_queued=carry)
        for limit, used, purchased in product((0, 100), (0, 40, 120), (0, 10)):
            svc = SimpleNamespace(
                status="active", expire_at=now + timedelta(days=2), data_limit=limit, used_bytes=used
            )
            out.append(
                renewal.compute(
                    svc, policy, days=30, data_bytes=purchased, addon=kind in renewal.ADDONS, now=now
                ).as_params()
            )
    return out


def main() -> None:
    with (
        patch.object(alerts, "native", None),
        patch.object(pricing, "native", None),
        patch.object(renewal, "native", None),
    ):
        baseline = cases()
    with (
        patch.object(alerts, "native", _pauru),
        patch.object(pricing, "native", _pauru),
        patch.object(renewal, "native", _pauru),
    ):
        actual = cases()
    for index, (a, b) in enumerate(zip(baseline, actual, strict=True)):
        if a != b:
            raise RuntimeError(f"Case {index} mismatch: {a!r} != {b!r}")
    transitions = 0
    for current, targets in renewal_state.TRANSITIONS.items():
        for wanted in (*renewal_state.STATES, "invalid"):
            if _pauru.allowed(current, wanted) != (wanted in targets):
                raise RuntimeError(f"Transition mismatch: {current} -> {wanted}")
            transitions += 1
    print(f"{len(actual) + transitions} Python/Rust comparisons passed")


if __name__ == "__main__":
    main()
