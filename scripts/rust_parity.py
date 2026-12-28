"""Run offline against the compiled development extension, with no panel, DB or Telegram calls."""

from datetime import UTC, datetime, timedelta, timezone
from itertools import product
from types import SimpleNamespace
from typing import Any
from unittest.mock import patch

from paurubot import _pauru
from paurubot.auth import rbac
from paurubot.bot import menu
from paurubot.core import alert_policy as alerts
from paurubot.core import formatting, pauses, pricing
from paurubot.db.models import DiscountKind, OrderKind, PaymentStatus
from paurubot.ledger import posting
from paurubot.payments import bonus, engine
from paurubot.payments.providers import stars
from paurubot.provisioning import renewal_policy as renewal
from paurubot.provisioning import renewal_state
from paurubot.worker import queue


def cases() -> list[Any]:
    out: list[Any] = []
    now = datetime(2026, 1, 1, tzinfo=UTC)
    for amount, rate in product((0, 1, 999, 1000, 1001, 2**53 + 1, 2**63 - 1, 2**80), (-5, 0, 1, 2, 2000)):
        out.append(stars.stars_for(amount, rate))
        out.append(engine.amount_due(SimpleNamespace(amount=amount), rate))
        for provider in ("card", "stars"):
            out.append(
                bonus.bonus_for(
                    [
                        {"provider": "*", "percent": 5, "max_bonus": 500},
                        {"provider": "card", "percent": 10, "min_amount": 1000},
                    ],
                    provider,
                    amount,
                )
            )
    for status, provider, late, credit, mismatch in product(
        PaymentStatus, ("card", "crypto"), (False, True), (-1, 0, 10), (False, True)
    ):
        row = SimpleNamespace(
            status=status,
            provider=provider,
            meta={"late_tx": late, "disputed_tx": True, "disputed_amount": credit},
            failure_reason="rial_order_mismatch" if mismatch else None,
        )
        out.append(engine.awaiting_review(row))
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
    for expiry, days in product(
        (
            None,
            now,
            now - timedelta(days=1),
            (now + timedelta(days=1)).astimezone(timezone(timedelta(hours=3, minutes=30))),
        ),
        (0, 1, 30),
    ):
        svc = SimpleNamespace(status="active", expire_at=expiry, data_limit=10, used_bytes=0)
        for kind in (OrderKind.RENEW, OrderKind.EXTRA_DAYS):
            policy = renewal.policy_for(kind, "extend_reset", queued=False, lapsed=False, carry_queued=False)
            out.append(
                renewal.compute(
                    svc, policy, days=days, data_bytes=0, addon=kind in renewal.ADDONS, now=now
                ).as_params()
            )
    floor = renewal.USAGE_CHECK_FLOOR
    for known, disabled, delta, before, used, limit in product(
        (True, False),
        (True, False),
        (None, -1, 0, 60, 61, 86401),
        (floor - 1, floor),
        (0, floor - 1, floor),
        (None, 0, 10**9),
    ):
        target = {
            "set_expire": True,
            "expire": now.isoformat(),
            "limit": limit,
            "reset": True,
            "before": {"used": before, "expire": (now - timedelta(days=1)).isoformat()},
        }
        info = SimpleNamespace(
            limits_known=known,
            status="disabled" if disabled else "active",
            expire_at=None if delta is None else now + timedelta(seconds=delta),
            data_limit=0,
            used_bytes=used,
        )
        out.extend((renewal.verify(target, info), renewal.reset_confirmed(target, info)))
    for n in (None, -(2**63), -1024, 0, 999, 1024, 2560, 2**20, 2**30, 2**63 - 1, 2**80):
        out.extend((formatting.money(n), formatting.size(n)))
    for text in ("۱۲۳۴۵۶۷۸۹۰", "٠١٢٣٤٥٦٧٨٩", "فروش ۲۳ 🧾", ""):
        out.append(formatting.to_latin_digits(text))
    for offset in range(-4000, 4000, 3):
        dt = now + timedelta(days=offset)
        out.append(formatting.gregorian_to_jalali(dt.year, dt.month, dt.day))
    keys = (
        "own_bot",
        "trial_enabled",
        "trial_hide_after_use",
        "referral_enabled",
        "download_apps",
        "wheel_enabled",
        "lottery_enabled",
        "panel_accounts_enabled",
        "miniapp_enabled",
    )
    for scheme in ("http", "https"):
        with patch.object(
            menu, "get_settings", return_value=SimpleNamespace(public_url=scheme + "://example.org")
        ):
            for flags in product((False, True), repeat=len(keys)):
                cfg: dict[str, Any] = dict(zip(keys, flags, strict=True))
                cfg["languages"] = ["fa", "en"]
                out.append(menu.available(cfg, trial_used=True))
                cfg["languages"] = ["fa"]
                out.append(menu.available(cfg))
                for mode in ("miniapp", "inline", "reply", "invalid"):
                    out.append(menu.menu_mode(dict(cfg, menu_mode=mode)))
    for prepared, held, vacation, status, now, expiry in product(
        (True, False),
        (True, False),
        (True, False),
        ("disabled", "active", "expired", "deleted"),
        (49, 51, 55),
        (99, 100, 101, 102, 103),
    ):
        out.append(pauses._action((100, 51, prepared, held, vacation, 50), now, status, expiry))
    for amount, balance, negative, shop, offset in product(
        (-100, 0, 1, 500, 10**12), (0, 1, 1000), (False, True), (1, 2), (-1, 0, 1)
    ):
        accounts = {
            key: SimpleNamespace(
                id=key, shop_id=1 if key == 2 else shop, balance=balance, allow_negative=negative
            )
            for key in (1, 2)
        }
        try:
            merged = posting._merge(
                [posting.Line(2, amount), posting.Line(1, -amount - 5), posting.Line(1, 5 + offset)]
            )
            out.append((merged, posting._project(1, merged, accounts)))
        except posting.LedgerError as exc:
            out.append((type(exc).__name__, str(exc)))
    for attempt, maximum, retry, kind, after, jitter in product(
        (0, 1, 2, 6, 7, 8, 9, 15),
        (1, 8, 16),
        (True, False),
        ("notify", "deliver_config_file"),
        (None, 0.0, 90.0, 7200.0),
        (0.8, 1.0, 1.2),
    ):
        with patch.object(queue.random, "uniform", return_value=jitter):
            job = queue.Claimed(1, kind, {}, attempt, maximum, None, "test")
            out.append(queue._retry_delay(job, retry, after))
    for role, narrow in product(
        (*rbac.MATRIX, "unknown"),
        (None, [], ["services.create", "panels.secrets", "unknown"], list(rbac.PERMISSIONS)),
    ):
        out.append(rbac.permissions_for(role, narrow))
        for perm in (*rbac.PERMISSIONS, "unknown"):
            out.append(rbac.allowed(role, perm, narrow))
    for role in rbac.MATRIX:
        for policy in (frozenset(), frozenset({"panels.read", "unknown"})):
            with patch.dict(rbac.MATRIX, {role: policy}):
                out.append(rbac.permissions_for(role))
                out.append(rbac.allowed(role, "panels.read"))
                out.append(rbac.allowed(role, "panels.write"))
    return out


def main() -> None:
    with (
        patch.object(alerts, "native", None),
        patch.object(pricing, "native", None),
        patch.object(renewal, "native", None),
        patch.object(menu, "native", None),
        patch.object(rbac, "native", None),
        patch.object(posting, "native", None),
        patch.object(queue, "native", None),
        patch.object(pauses, "native", None),
        patch.object(formatting, "native", None),
        patch.object(bonus, "native", None),
        patch.object(engine, "native", None),
        patch.object(stars, "native", None),
    ):
        for role in rbac.MATRIX:
            if _pauru.grants(role.value, None) != rbac.permissions_for(role):
                raise RuntimeError(f"Standalone policy mismatch for {role}")
        baseline = cases()
    with (
        patch.object(alerts, "native", _pauru),
        patch.object(pricing, "native", _pauru),
        patch.object(renewal, "native", _pauru),
        patch.object(menu, "native", _pauru),
        patch.object(rbac, "native", _pauru),
        patch.object(posting, "native", _pauru),
        patch.object(queue, "native", _pauru),
        patch.object(pauses, "native", _pauru),
        patch.object(formatting, "native", _pauru),
        patch.object(bonus, "native", _pauru),
        patch.object(engine, "native", _pauru),
        patch.object(stars, "native", _pauru),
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
