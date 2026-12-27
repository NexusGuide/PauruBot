from datetime import UTC, datetime, timedelta

from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core import settings
from paurubot.db.base import utcnow
from paurubot.db.models import (
    Customer,
    Order,
    OrderStatus,
    PanelKind,
    Service,
    ServiceStatus,
    Shop,
    ShopStatus,
)
from paurubot.native import core as native
from paurubot.provisioning import lifecycle


async def request(db: AsyncSession, c: Customer, sid: int, days: int = 1, reason: str = "") -> bool:
    cfg = await settings.load(db, c.shop_id)
    staff = bool(reason.strip())
    if reason and (not staff or len(reason) > 240):
        return False
    if (
        (not staff and not cfg.get("pause_enabled"))
        or c.is_banned
        or not 1 <= days <= (90 if staff else int(cfg.get("pause_days") or 1))
    ):
        return False
    s = await db.scalar(
        select(Service)
        .where(Service.shop_id == c.shop_id, Service.customer_id == c.id, Service.id == sid)
        .with_for_update()
        .execution_options(populate_existing=True)
    )
    if (
        not s
        or s.is_trial
        or s.status != ServiceStatus.ACTIVE
        or not s.expire_at
        or s.disabled_reason
        or (s.pause_state or {}).get("until")
    ):
        return False
    if (
        not s.panel
        or not s.panel.is_active
        or s.panel.shop_id != c.shop_id
        or s.panel.national_mode
        or s.panel.kind
        not in (PanelKind.MARZBAN, PanelKind.PASARGUARD, PanelKind.MARZNESHIN, PanelKind.REMNAWAVE)
    ):
        return False
    if await db.scalar(
        select(Order.id)
        .where(
            Order.service_id == s.id,
            Order.status.in_(
                [
                    OrderStatus.PAID,
                    OrderStatus.PROVISIONING,
                    OrderStatus.AWAITING_PAYMENT,
                    OrderStatus.PENDING,
                ]
            ),
        )
        .limit(1)
    ):
        return False
    now = utcnow()
    seconds = int((s.expire_at - now).total_seconds())
    if seconds <= 0 or (not staff and seconds < int(cfg.get("pause_min_days") or 0) * 86400):
        return False
    if not staff and cfg.get("pause_plans") and s.plan_id not in cfg["pause_plans"]:
        return False
    old = s.pause_state or {}
    count = old.get("count", 0) if old.get("expiry") == int(s.expire_at.timestamp()) else 0
    if not staff and count >= int(cfg.get("pause_count") or 1):
        return False
    s.pause_state = {
        "owner": c.id,
        "start": int(now.timestamp()),
        "until": int((now + timedelta(days=days)).timestamp()),
        "remaining": seconds,
        "expiry": int(s.expire_at.timestamp()),
        "count": count if staff else count + 1,
        "reason": reason,
        "history": old.get("history", []) if old.get("owner") == c.id else [],
    }
    await db.flush()
    return True


def _action(snapshot: tuple[int, int, bool, bool, bool, int], now: int, status: str, expiry: int) -> str:
    if native is not None:
        return str(native.pause_action(snapshot, now, status, expiry))
    original, until, prepared, held, vacation, remaining = snapshot
    if not held:
        if expiry != original or status not in ("active", "disabled"):
            return "cancel"
        if not prepared:
            return "prepare" if status == "active" and now < until else "cancel"
        if status == "disabled":
            return "held"
        if now >= until:
            return "cancel"
        return "disable" if expiry > now else "wait"
    if now < until or not vacation:
        return "wait"
    target = until + remaining
    # A split write can leave just the enable operation outstanding. A one-second
    # pause with unchanged original expiry still needs the new expiry written.
    if status == "disabled" and abs(expiry - target) <= 1 and (expiry == target or expiry != original):
        return "enable"
    if expiry == original and status in ("disabled", "expired"):
        return "restore"
    return "verify"


async def process(db: AsyncSession, s: Service) -> None:
    async with lifecycle.exclusive(db, s):
        state = s.pause_state or {}
        if not state.get("until") or s.status == ServiceStatus.DELETED or state["owner"] != s.customer_id:
            return
        c = await db.get(Customer, s.customer_id)
        shop = await db.get(Shop, s.shop_id)
        if (
            not c
            or c.is_banned
            or c.shop_id != s.shop_id
            or not shop
            or shop.status != ShopStatus.ACTIVE
            or not s.panel.is_active
            or s.panel.shop_id != s.shop_id
        ):
            return
        if s.disabled_reason not in (None, "vacation"):
            return
        now = int(utcnow().timestamp())
        until = state["until"]
        driver = await lifecycle.driver_for(s.panel)
        ref = lifecycle.ref(s)
        remote = await driver.get_user(ref)
        if not remote or not remote.expire_at or not remote.limits_known:
            return
        expiry = int(remote.expire_at.timestamp())
        snapshot = (
            state["expiry"],
            until,
            bool(state.get("prepared")),
            bool(state.get("held")),
            s.disabled_reason == "vacation",
            state["remaining"],
        )
        action = _action(snapshot, now, remote.status, expiry)
        if action == "wait":
            return
        if action == "cancel":
            s.pause_state = None
            return
        if action == "prepare":
            s.pause_state = {**state, "prepared": True, "start": now, "remaining": expiry - now}
            return
        if action in ("disable", "held"):
            if action == "disable":
                remote = await driver.update_user(ref, enabled=False)
                if remote.status != "disabled":
                    raise RuntimeError("pause not confirmed")
                state = {**state, "remaining": expiry - now, "start": now}
            s.disabled_reason = "vacation"
            s.status = ServiceStatus.DISABLED
            s.pause_state = {**state, "held": True}
            return
        target = until + state["remaining"]
        if action == "enable":
            remote = await driver.update_user(ref, enabled=True)
        elif action == "restore":
            remote = await driver.update_user(
                ref, enabled=True, expire_at=datetime.fromtimestamp(target, UTC)
            )
        if (
            remote.status != "active"
            or not remote.expire_at
            or abs(int(remote.expire_at.timestamp()) - target) > 1
        ):
            return
        s.status = ServiceStatus.ACTIVE
        s.expire_at = remote.expire_at
        s.disabled_reason = None
        s.pause_state = {
            "expiry": int(s.expire_at.timestamp()),
            "count": state["count"],
            "owner": s.customer_id,
            "history": [
                *state["history"][-19:],
                {
                    "start": state["start"],
                    "end": until,
                    "remaining": state["remaining"],
                    "staff": bool(state.get("reason")),
                },
            ],
        }


async def resume(db: AsyncSession, c: Customer, sid: int, *, staff: bool = False) -> bool:
    s = await db.scalar(
        select(Service)
        .where(Service.shop_id == c.shop_id, Service.customer_id == c.id, Service.id == sid)
        .with_for_update()
        .execution_options(populate_existing=True)
    )
    if not s or c.is_banned or s.disabled_reason != "vacation":
        return False
    state = s.pause_state or {}
    now = int(utcnow().timestamp())
    if (
        state.get("owner") != c.id
        or not state.get("held")
        or state["until"] <= now
        or (state.get("reason") and not staff)
    ):
        return False
    s.pause_state = {**state, "until": now}
    await db.flush()
    return True
