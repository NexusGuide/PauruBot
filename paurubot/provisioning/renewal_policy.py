"""Renewal policy engine: what a renewal or add-on does to a service's time and data.

Every change that extends an existing service (renew, upgrade, extra volume, extra days) follows
one explicit policy with an independent rule for time and for data:

- ``append``: add to what is left (time from the current end date, data on top of the remainder);
- ``reset``: start again from now / from the purchased amount, discarding what is left;
- ``keep``: leave it as it is.

The absolute end state (target) is computed once, before the panel is touched, and stored on the
order so a retried job applies exactly the same values. After the panel call the bot reads the
account back and checks that the panel really holds the target (``verify``).
"""

from __future__ import annotations

from dataclasses import dataclass
from datetime import UTC, datetime, timedelta
from typing import Any, Literal

from paurubot.db.models import OrderKind, Service, ServiceStatus
from paurubot.native import core as native
from paurubot.panels import PanelError, PanelUser

Rule = Literal["append", "reset", "keep"]
RULES: tuple[str, ...] = ("append", "reset", "keep")


@dataclass(frozen=True, slots=True)
class Policy:
    time: Rule
    volume: Rule
    reset_usage: bool

    def as_dict(self) -> dict[str, object]:
        return {"time": self.time, "volume": self.volume, "reset_usage": self.reset_usage}


# The four renewal modes a plan, panel or shop can choose (SVC-13), as explicit policies.
MODE_POLICIES: dict[str, Policy] = {
    "extend_reset": Policy("append", "reset", True),
    "extend_carry": Policy("append", "append", False),
    "restart_reset": Policy("reset", "reset", True),
    "restart_carry": Policy("reset", "append", True),
}
RENEW_MODES: tuple[str, ...] = tuple(MODE_POLICIES)
DEFAULT_MODE = "extend_reset"

# A lapsed service has nothing left worth carrying: it always starts a fresh period.
LAPSED = frozenset({ServiceStatus.EXPIRED, ServiceStatus.LIMITED, ServiceStatus.DISABLED})
FRESH = Policy("reset", "reset", True)

# Fixed policies of the other kinds of change.
KIND_POLICIES: dict[OrderKind, Policy] = {
    OrderKind.UPGRADE: Policy("reset", "reset", True),
    OrderKind.EXTRA_VOLUME: Policy("keep", "append", False),
    OrderKind.EXTRA_DAYS: Policy("append", "keep", False),
}
ADDONS = frozenset({OrderKind.EXTRA_VOLUME, OrderKind.EXTRA_DAYS})


class UnsupportedChange(ValueError):
    """The order kind has no renewal policy (it does not change an existing service's limits)."""


def policy_for(
    kind: OrderKind,
    mode: str = DEFAULT_MODE,
    *,
    queued: bool = False,
    lapsed: bool = False,
    carry_queued: bool = False,
) -> Policy:
    """The policy a change of `kind` follows. `mode` only matters for renewals."""
    if native is not None:
        result = native.policy(kind, mode or DEFAULT_MODE, queued, lapsed, carry_queued)
        if result is None:
            raise UnsupportedChange(kind.value)
        return Policy(*result)
    if kind == OrderKind.RENEW:
        if lapsed:
            return FRESH
        policy = MODE_POLICIES.get(mode, MODE_POLICIES[DEFAULT_MODE])
        if queued and not carry_queued and policy.volume == "append":
            # A queued renewal starts when the period ends, with fresh data.
            policy = MODE_POLICIES[DEFAULT_MODE]
        return policy
    if kind in KIND_POLICIES:
        return KIND_POLICIES[kind]
    raise UnsupportedChange(kind.value)


@dataclass(frozen=True, slots=True)
class Snapshot:
    """What the service had right before the change (kept for verification and audit)."""

    expire: datetime | None
    limit: int
    used: int
    status: str

    @classmethod
    def of(cls, service: Service) -> Snapshot:
        status = service.status.value if isinstance(service.status, ServiceStatus) else str(service.status)
        return cls(service.expire_at, int(service.data_limit or 0), int(service.used_bytes or 0), status)

    def as_dict(self) -> dict[str, object]:
        return {
            "expire": self.expire.isoformat() if self.expire else None,
            "limit": self.limit,
            "used": self.used,
            "status": self.status,
        }


@dataclass(frozen=True, slots=True)
class Target:
    """The absolute end state of a change: no deltas, so applying it twice changes nothing."""

    policy: Policy
    before: Snapshot
    set_expire: bool
    expire: datetime | None
    limit: int | None  # None: leave the data limit alone; 0: unlimited
    reset: bool

    def as_params(self) -> dict[str, object]:
        """The JSON shape stored in ``order.params["target"]``."""
        return {
            "set_expire": self.set_expire,
            "expire": self.expire.isoformat() if self.expire else None,
            "limit": self.limit,
            "reset": self.reset,
            "policy": self.policy.as_dict(),
            "before": self.before.as_dict(),
        }


def _now() -> datetime:
    return datetime.now(UTC).replace(microsecond=0)


def compute(
    service: Service,
    policy: Policy,
    *,
    days: int,
    data_bytes: int,
    addon: bool = False,
    now: datetime | None = None,
) -> Target:
    """Apply `policy` to the service's current state.

    `days` / `data_bytes` are the amounts being bought (0 means unlimited for a plan). An add-on
    (`addon=True`) never turns an unlimited figure into a limited one.
    """
    now = now or _now()
    before = Snapshot.of(service)

    # Time.
    set_expire, expire = False, None
    if native is not None:
        remaining = None
        if before.expire is not None:
            remaining = 0
            if policy.time == "append" and days > 0:
                remaining = (before.expire - now) // timedelta(microseconds=1)
        set_expire, offset = native.expiry(policy.time, remaining, days, addon)
        if offset is not None:
            # Preserve the original local calendar when extending across a UTC offset change.
            if before.expire is not None and remaining is not None and remaining > 0:
                expire = before.expire + timedelta(microseconds=offset - remaining)
            else:
                expire = now + timedelta(microseconds=offset)
    elif policy.time != "keep":
        if addon and before.expire is None:
            pass  # extra days on a service without an end date: nothing to extend
        elif days <= 0:
            set_expire = True  # an unlimited-time plan
        else:
            set_expire = True
            current = before.expire
            start = current if policy.time == "append" and current and current > now else now
            expire = start + timedelta(days=days)

    # Data.
    reset = policy.reset_usage
    limit: int | None = None
    if native is not None and all(-(1 << 63) <= n < 1 << 63 for n in (before.limit, before.used, data_bytes)):
        limit, reset = native.volume(policy.volume, reset, before.limit, before.used, data_bytes, addon)
    elif policy.volume != "keep":
        if not addon and data_bytes <= 0:
            limit = 0  # an unlimited-data plan; resetting usage only makes sense with a fresh volume
            reset = policy.volume == "reset"
        elif addon and before.limit == 0:
            limit = 0  # unlimited stays unlimited
            reset = False
        else:
            remaining = max(0, before.limit - before.used) if before.limit else 0
            allowance = data_bytes if policy.volume == "reset" else remaining + data_bytes
            limit = allowance if reset else before.used + allowance
    return Target(policy, before, set_expire, expire, limit, reset)


# --- verification -------------------------------------------------------------------------

# Day-based panels need rounding slack, but it must never overlap the previous expiry.
EXPIRE_SLACK = timedelta(hours=26)
PRECISE_EXPIRE_SLACK = timedelta(minutes=5)
LIMIT_SLACK = 16 * 1024**2  # panels that count data in (fractional) GB round a little
USAGE_CHECK_FLOOR = 128 * 1024**2  # below this the reset cannot be told apart from new traffic


class NotConfirmed(PanelError):
    """The panel does not show the change after it was applied. Retrying re-applies the target."""

    def __init__(self, problems: list[str]) -> None:
        super().__init__("renewal not confirmed by panel: " + ", ".join(problems))
        self.problems = problems


def _parse(value: object) -> datetime | None:
    if not value:
        return None
    parsed = datetime.fromisoformat(str(value))
    return parsed if parsed.tzinfo else parsed.replace(tzinfo=UTC)


def _micros(value: datetime | None) -> int | None:
    if value is None:
        return None
    return (value - datetime(1970, 1, 1, tzinfo=UTC)) // timedelta(microseconds=1)


def verify(target: dict[str, Any], info: PanelUser, *, check_enabled: bool = True) -> list[str]:
    """Problems found comparing the panel's account with a stored target; empty when confirmed."""
    if native is not None and info.limits_known:
        before = target.get("before") or {}
        set_expire = bool(target.get("set_expire"))
        wanted = _parse(target.get("expire")) if set_expire else None
        previous = _parse(before.get("expire")) if wanted else None
        limit = target.get("limit")
        return list(
            native.verify(
                (
                    set_expire,
                    _micros(wanted),
                    _micros(previous),
                    int(limit) if limit is not None else None,
                    bool(target.get("reset")),
                    int(before.get("used") or 0),
                ),
                (
                    bool(check_enabled and info.status == "disabled"),
                    True,
                    _micros(info.expire_at) if set_expire else None,
                    int(info.data_limit or 0) if limit is not None else 0,
                    int(info.used_bytes or 0) if target.get("reset") else 0,
                ),
            )
        )
    problems: list[str] = []
    if check_enabled and info.status == "disabled":
        problems.append("still_disabled")
    if not info.limits_known:
        return problems  # the panel cannot report limits (PNL-11); ours are authoritative
    if target.get("set_expire"):
        wanted = _parse(target.get("expire"))
        actual = info.expire_at
        if wanted is None:
            if actual is not None:
                problems.append("expire_mismatch")
        else:
            previous = _parse((target.get("before") or {}).get("expire"))
            # With no snapshot there is no evidence of the size of the change.
            slack = PRECISE_EXPIRE_SLACK
            if previous is not None:
                change = abs(wanted - previous)
                slack = min(EXPIRE_SLACK, change / 2) if change else EXPIRE_SLACK
            if actual is None or abs(actual - wanted) > slack:
                problems.append("expire_mismatch")
    limit = target.get("limit")
    if limit is not None:
        wanted_limit, actual_limit = int(limit), int(info.data_limit or 0)
        if wanted_limit == 0:
            if actual_limit != 0:
                problems.append("limit_mismatch")
        elif abs(actual_limit - wanted_limit) > max(LIMIT_SLACK, wanted_limit // 1000):
            problems.append("limit_mismatch")
    before = target.get("before") or {}
    used_before = int(before.get("used") or 0)
    if target.get("reset") and used_before >= USAGE_CHECK_FLOOR and int(info.used_bytes) >= used_before:
        problems.append("usage_not_reset")
    return problems


def can_confirm(info: PanelUser) -> bool:
    """Whether the panel's account can prove (or disprove) a target.

    Panels that cannot report limits (PNL-11) only show usage and the enabled flag, so ``verify``
    passes for them whatever the panel holds. Their account is no evidence either way.
    """
    return bool(info.limits_known)


def reset_untracked(target: dict[str, Any], params: dict[str, Any]) -> bool:
    """An old destructive target has no evidence of whether its reset already ran.

    New targets store protocol=1 atomically with the target BEFORE any panel call. A legacy
    absence is not permission to reset, auto-complete or refund; staff must resolve it.
    """
    if native is not None:
        return bool(
            native.flow_untracked(
                bool(target.get("reset")),
                bool(params.get("reset_done")),
                bool(params.get("reset_attempted")),
                params.get("reset_protocol") == 1,
            )
        )
    return bool(
        target.get("reset")
        and not params.get("reset_done")
        and not params.get("reset_attempted")
        and params.get("reset_protocol") != 1
    )


def reset_pending(params: dict[str, Any]) -> bool:
    """A reset was reserved durably, but its response was never recorded."""
    if native is not None:
        return bool(native.flow_pending(bool(params.get("reset_attempted")), bool(params.get("reset_done"))))
    return bool(params.get("reset_attempted") and not params.get("reset_done"))


def reset_confirmed(target: dict[str, Any], info: PanelUser) -> bool:
    """Conservative read-back evidence for a reset whose response was lost.

    Low pre-reset traffic and blind panels cannot distinguish a reset from an unchanged account.
    Those orders stay uncertain for staff; repeating a destructive reset is not safe.
    """
    before = int((target.get("before") or {}).get("used") or 0)
    if native is not None and target.get("reset") and can_confirm(info):
        return bool(native.reset_confirmed(True, True, before, int(info.used_bytes)))
    return bool(
        target.get("reset")
        and can_confirm(info)
        and before >= USAGE_CHECK_FLOOR
        and 0 <= int(info.used_bytes) < before
    )


def untouched(target: dict[str, Any]) -> dict[str, Any] | None:
    """The state the panel shows when a change was never applied, in the shape `verify` takes."""
    before = target.get("before")
    if not isinstance(before, dict):
        return None
    return {
        "set_expire": bool(target.get("set_expire")),
        "expire": before.get("expire"),
        "limit": before.get("limit") if target.get("limit") is not None else None,
        "reset": False,
    }


def should_verify(panel_options: dict[str, Any] | None, driver: object) -> bool:
    """Verification is on unless the panel (option) or its driver opts out."""
    if native is not None:
        disabled = (panel_options or {}).get("verify_renewals") is False
        return bool(
            native.flow_verify_enabled(
                disabled, not disabled and bool(getattr(driver, "verify_changes", True))
            )
        )
    if (panel_options or {}).get("verify_renewals") is False:
        return False
    return bool(getattr(driver, "verify_changes", True))
