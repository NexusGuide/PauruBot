"""Partner-mode dedicated bots: multi-panel auto-admin provisioning, parent-gateway inheritance,
anti-bypass floor pricing, commission snapshots, and manual payouts (v0.1.3)."""

from __future__ import annotations

import re
import secrets
from contextlib import suppress
from datetime import timedelta
from typing import Any

from sqlalchemy import func, select, update
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core import settings as shop_settings
from paurubot.db.base import utcnow
from paurubot.db.models import (
    Customer,
    Order,
    Panel,
    PanelKind,
    Plan,
    Service,
    ServiceStatus,
    Shop,
    ShopStatus,
    Staff,
    StaffRole,
    UsernameMethod,
)
from paurubot.db.models.partner import (
    PartnerBotConfig,
    PartnerOrderLedger,
    PartnerPanelBinding,
    PartnerPayout,
)
from paurubot.native import core as native

PARTNER_MODE = "partner_panels"
OWN_PANEL_MODE = "own_panel"
COMMISSION_MODES = frozenset({"percent", "markup"})

# Panel kinds where we automatically provision an isolated, system-managed hidden admin account.
AUTO_ADMIN_KINDS = frozenset({PanelKind.PASARGUARD, PanelKind.MARZBAN, PanelKind.MARZNESHIN})

# Gateways that MUST NOT be inherited by partner bots (card would allow partner self-approval).
FORBIDDEN_PARTNER_GATEWAYS = frozenset({"card"})

# Settings a partner may override with its own credential for the gateway it uses. Anything else
# (toggles, prices, parent-wide infrastructure) stays with the parent.
GATEWAY_CREDENTIALS: dict[str, tuple[str, ...]] = {
    "tonpay": ("tonpay_api_key",),
    "zarinpal": ("zarinpal_merchant",),
    "nowpayments": ("nowpayments_api_key", "nowpayments_ipn_secret"),
    "plisio": ("plisio_api_key",),
    "rialit": ("rialit_api_key",),
    "tetraminator": ("tetraminator_api_key",),
    "atlaspay": ("atlaspay_api_key", "atlaspay_webhook_secret"),
    "crypto": ("trongrid_api_key", "toncenter_api_key", "tron_address", "ton_address"),
}


def sanitize_gateway_overrides(
    allowed_gateways: list[str] | tuple[str, ...] | None,
    overrides: dict[str, Any] | None,
) -> dict[str, dict[str, str]]:
    """Keep only credential overrides for gateways this partner may use, and only known keys."""
    allowed = set(sanitize_allowed_gateways(allowed_gateways))
    if not isinstance(overrides, dict):
        return {}
    clean: dict[str, dict[str, str]] = {}
    for raw_gateway, values in overrides.items():
        gateway = str(raw_gateway).strip().lower()
        keys = GATEWAY_CREDENTIALS.get(gateway, ())
        if gateway not in allowed or not keys or not isinstance(values, dict):
            continue
        for raw_key, raw_value in values.items():
            key = str(raw_key).strip()
            if key not in keys or not isinstance(raw_value, str):
                continue
            text = raw_value.strip()
            if text:
                clean.setdefault(gateway, {})[key] = text[:512]
    return clean


PARTNER_STARTING_SETTINGS: dict[str, Any] = {
    "bot_enabled": True,
    "card_enabled": False,
    "trial_enabled": False,
    "extras_enabled": False,
    "upgrade_enabled": False,
    "referral_enabled": False,
    "panel_accounts_enabled": False,
    "guest_buy_enabled": False,
    "stars_enabled": False,
}


class PartnerBotError(Exception):
    def __init__(self, key: str, **detail: Any) -> None:
        super().__init__(key)
        self.key = key
        self.detail = detail


def is_partner_shop(shop: Shop | None) -> bool:
    return shop is not None and getattr(shop, "own_mode", None) == PARTNER_MODE


def sanitize_allowed_gateways(gateways: list[str] | tuple[str, ...] | None) -> list[str]:
    """Filter out forbidden/duplicate gateway names."""
    if native is not None:
        return list(native.flow_gateways([str(v) for v in gateways or []]))
    out: list[str] = []
    seen: set[str] = set()
    for raw in gateways or []:
        name = str(raw).strip().lower()
        if not name or name in FORBIDDEN_PARTNER_GATEWAYS or name in seen:
            continue
        seen.add(name)
        out.append(name)
    return out


def effective_floor_rates(
    cfg: PartnerBotConfig,
    binding: PartnerPanelBinding | None = None,
) -> tuple[int, int]:
    """Return (min_price_per_gb, min_price_per_day) applying optional per-panel overrides."""
    min_gb = (
        int(binding.min_price_per_gb_override)
        if binding is not None and binding.min_price_per_gb_override is not None
        else int(cfg.min_price_per_gb or 0)
    )
    min_day = (
        int(binding.min_price_per_day_override)
        if binding is not None and binding.min_price_per_day_override is not None
        else int(cfg.min_price_per_day or 0)
    )
    return max(0, min_gb), max(0, min_day)


def calculate_floor_price(
    cfg: PartnerBotConfig,
    binding: PartnerPanelBinding | None,
    *,
    data_gb: int,
    days: int,
) -> int:
    """Calculate minimum allowed price (Toman) for a plan, validating unlimited GB/days rules."""
    gb = int(data_gb or 0)
    d = int(days or 0)
    if native is not None:
        rate_gb, rate_day = effective_floor_rates(cfg, binding)
        try:
            return int(
                native.partner_floor(
                    (gb, rate_gb, bool(cfg.allow_unlimited_gb), int(cfg.min_unlimited_gb_price or 0)),
                    (d, rate_day, bool(cfg.allow_unlimited_days), int(cfg.min_unlimited_days_price or 0)),
                )
            )
        except ValueError as exc:
            raise PartnerBotError(str(exc)) from exc
        except OverflowError:
            pass  # Inputs outside the database integer range use arbitrary precision.
    if gb < 0 or d < 0:
        raise PartnerBotError("invalid_plan_limits")
    min_gb, min_day = effective_floor_rates(cfg, binding)

    if gb == 0:
        if not cfg.allow_unlimited_gb:
            raise PartnerBotError("partner_unlimited_gb_forbidden")
        gb_cost = max(0, int(cfg.min_unlimited_gb_price or 0))
    else:
        gb_cost = gb * min_gb

    if d == 0:
        if not cfg.allow_unlimited_days:
            raise PartnerBotError("partner_unlimited_days_forbidden")
        day_cost = max(0, int(cfg.min_unlimited_days_price or 0))
    else:
        day_cost = d * min_day

    return gb_cost + day_cost


def validate_partner_plan_price(
    cfg: PartnerBotConfig,
    binding: PartnerPanelBinding | None,
    *,
    data_gb: int,
    days: int,
    price: int,
) -> int:
    """Validate plan price against floor price; returns the floor price if valid."""
    floor = calculate_floor_price(cfg, binding, data_gb=data_gb, days=days)
    if int(price) < floor:
        raise PartnerBotError("partner_price_below_floor", floor=floor, price=int(price))
    return floor


def validate_partner_extra_prices(
    cfg: PartnerBotConfig,
    *,
    extra_gb_price: int | None = None,
    extra_day_price: int | None = None,
) -> None:
    """Prevent partner from bypassing floor pricing via cheap extra GB / extra days."""
    min_gb = max(0, int(cfg.min_price_per_gb or 0))
    min_day = max(0, int(cfg.min_price_per_day or 0))
    if extra_gb_price is not None and int(extra_gb_price) < min_gb:
        raise PartnerBotError("partner_extra_gb_below_floor", floor=min_gb)
    if extra_day_price is not None and int(extra_day_price) < min_day:
        raise PartnerBotError("partner_extra_day_below_floor", floor=min_day)


def clamp_partner_trial(
    cfg: PartnerBotConfig,
    *,
    enabled: bool,
    gb: int,
    days: int,
    daily_quota: int,
) -> dict[str, Any]:
    """Enforce parent trial policy caps on partner bot."""
    if native is not None and cfg.allow_trials:
        with suppress(OverflowError):
            active, volume, duration, quota = native.partner_trial(
                True,
                bool(enabled),
                (int(gb or 1), int(days or 1), int(daily_quota or 0)),
                (int(cfg.trial_max_gb or 1), int(cfg.trial_max_days or 1), int(cfg.trial_max_daily or 0)),
            )
            return dict(enabled=active, gb=volume, days=duration, daily_quota=quota)
    if not cfg.allow_trials:
        return {"enabled": False, "gb": 0, "days": 0, "daily_quota": 0}
    return {
        "enabled": bool(enabled),
        "gb": max(1, min(int(gb or 1), max(1, int(cfg.trial_max_gb or 1)))),
        "days": max(1, min(int(days or 1), max(1, int(cfg.trial_max_days or 1)))),
        "daily_quota": max(0, min(int(daily_quota or 0), max(0, int(cfg.trial_max_daily or 0)))),
    }


def filter_allowed_groups(
    all_groups: list[dict[str, str]],
    allowed_group_ids: list[str] | None,
) -> list[dict[str, str]]:
    """Restrict panel options/groups strictly to parent-approved group IDs (when specified)."""
    if native is not None:
        indices = native.flow_groups(
            [str(g.get("id") or "") for g in all_groups], [str(v) for v in allowed_group_ids or []]
        )
        return [all_groups[i] for i in indices]
    allowed = {str(g).strip() for g in (allowed_group_ids or []) if str(g).strip()}
    if not allowed:
        return list(all_groups)
    return [g for g in all_groups if str(g.get("id") or "").strip() in allowed]


def validate_group_selection(
    requested_group_ids: list[str] | None,
    allowed_group_ids: list[str] | None,
) -> list[str]:
    """Validate and normalize group_ids chosen by partner against binding's allowed_group_ids."""
    cleaned = [str(g).strip() for g in (requested_group_ids or []) if str(g).strip()]
    allowed = [str(g).strip() for g in (allowed_group_ids or []) if str(g).strip()]
    if not allowed:
        return cleaned
    allowed_set = set(allowed)
    if not cleaned:
        # Automatically enforce parent's allowed groups when partner leaves selection empty!
        return allowed
    disallowed = [g for g in cleaned if g not in allowed_set]
    if disallowed:
        raise PartnerBotError("partner_group_not_allowed", disallowed=disallowed)
    return cleaned


def sanitize_commission_tiers(tiers: list[dict[str, Any]] | None) -> list[dict[str, int]]:
    """Normalize tiered monthly sales commission rules sorted ascending by min_sales."""
    out: list[dict[str, int]] = []
    for row in tiers or []:
        if not isinstance(row, dict):
            continue
        try:
            min_sales = max(0, int(row.get("min_sales", 0)))
            percent = max(0, min(100, int(row.get("percent", 0))))
        except (TypeError, ValueError):
            continue
        out.append({"min_sales": min_sales, "percent": percent})
    out.sort(key=lambda item: item["min_sales"])
    return out


def resolve_commission_percent(
    cfg: PartnerBotConfig,
    *,
    order_kind: str = "purchase",
    monthly_gross_sales: int = 0,
) -> int:
    """Resolve effective commission % using renewal override and/or monthly sales tiers."""
    base_pct = max(0, min(100, int(cfg.commission_percent or 0)))
    kind = str(order_kind or "purchase").lower()
    if native is not None:
        with suppress(OverflowError):
            rows = sanitize_commission_tiers(getattr(cfg, "commission_tiers", None))
            return int(
                native.partner_percent(
                    base_pct,
                    kind,
                    monthly_gross_sales,
                    [(t["min_sales"], t["percent"]) for t in rows],
                    getattr(cfg, "renewal_commission_percent", None),
                )
            )
    if "renew" in kind and getattr(cfg, "renewal_commission_percent", None) is not None:
        return max(0, min(100, int(cfg.renewal_commission_percent or 0)))
    tiers = sanitize_commission_tiers(getattr(cfg, "commission_tiers", None))
    if tiers:
        matched = base_pct
        for tier in tiers:
            if monthly_gross_sales >= tier["min_sales"]:
                matched = tier["percent"]
        return matched
    return base_pct


def calculate_partner_share(
    *,
    sale_amount: int,
    floor_cost: int,
    mode: str,
    commission_percent: int,
) -> int:
    """Calculate partner's earned share in Toman under either 'percent' or 'markup' mode."""
    sale = max(0, int(sale_amount))
    floor = max(0, int(floor_cost))
    if native is not None:
        with suppress(OverflowError):
            return int(native.partner_share(sale, floor, mode, int(commission_percent or 0)))
    if mode == "markup":
        return max(0, sale - floor)
    pct = max(0, min(100, int(commission_percent or 0)))
    return (sale * pct) // 100


async def get_config(session: AsyncSession, shop_id: int) -> PartnerBotConfig | None:
    return await session.scalar(select(PartnerBotConfig).where(PartnerBotConfig.shop_id == shop_id))


async def list_bindings(
    session: AsyncSession, shop_id: int, *, active_only: bool = False
) -> list[PartnerPanelBinding]:
    q = select(PartnerPanelBinding).where(PartnerPanelBinding.shop_id == shop_id)
    if active_only:
        q = q.where(PartnerPanelBinding.is_active.is_(True))
    return list(await session.scalars(q.order_by(PartnerPanelBinding.id)))


async def binding_for_panel(session: AsyncSession, shop_id: int, panel_id: int) -> PartnerPanelBinding | None:
    """Resolve a binding by either its child_panel_id or parent_panel_id."""
    return await session.scalar(
        select(PartnerPanelBinding).where(
            PartnerPanelBinding.shop_id == shop_id,
            (PartnerPanelBinding.child_panel_id == panel_id)
            | (PartnerPanelBinding.parent_panel_id == panel_id),
        )
    )


async def effective_payment_cfg(
    session: AsyncSession,
    shop_id: int,
    provider_name: str | None = None,
) -> tuple[dict[str, Any], set[str] | None]:
    """Return `(cfg, allowed_providers_or_None)` for payment operations.

    For partner bots, loads parent shop's gateway credentials dynamically in memory without
    copying any parent secret into the child shop's `shop_settings`, and restricts methods
    strictly to `PartnerBotConfig.allowed_gateways` (never allowing 'card').
    """
    cfg_row = await get_config(session, shop_id)
    if cfg_row is None:
        return await shop_settings.load(session, shop_id), None

    from paurubot.core import child_features

    if not await child_features.is_enabled(session, shop_id, "online_gateways"):
        return {}, set()
    allowed = set(sanitize_allowed_gateways(cfg_row.allowed_gateways))
    if cfg_row.hold_sales:
        return {}, set()
    if provider_name is not None and provider_name not in allowed:
        return {}, allowed

    parent_cfg = await shop_settings.load(session, cfg_row.parent_shop_id)
    child_cfg = await shop_settings.load(session, shop_id)
    # Merge: gateway secrets & provider toggles come from parent; topup bounds/currency/UX stay child-safe
    merged = dict(parent_cfg)
    merged["card_enabled"] = False
    merged["card_accounts"] = []
    for gateway, values in (cfg_row.gateway_overrides or {}).items():
        if gateway not in allowed or not isinstance(values, dict):
            continue
        for key, value in values.items():
            if key in GATEWAY_CREDENTIALS.get(gateway, ()) and isinstance(value, str) and value.strip():
                merged[key] = value.strip()
    for k in ("min_topup", "max_topup", "payment_expire_minutes", "payment_bonus_tiers"):
        if k in child_cfg:
            merged[k] = child_cfg[k]
    return merged, allowed


async def enforce_floor_on_plans(session: AsyncSession, shop_id: int, cfg: PartnerBotConfig) -> int:
    """Pause any active partner plan whose price falls below the current floor or violates unlimited rules."""
    plans = list(await session.scalars(select(Plan).where(Plan.shop_id == shop_id, Plan.is_active.is_(True))))
    if not plans:
        return 0
    bindings = await list_bindings(session, shop_id)
    by_panel: dict[int, PartnerPanelBinding] = {}
    for b in bindings:
        if b.child_panel_id:
            by_panel[b.child_panel_id] = b
        by_panel[b.parent_panel_id] = b

    paused = 0
    for plan in plans:
        binding = by_panel.get(plan.panel_id) if plan.panel_id else None
        if binding is not None and not binding.is_active:
            plan.is_active = False
            paused += 1
            continue
        try:
            validate_partner_plan_price(
                cfg,
                binding,
                data_gb=int(plan.data_gb or 0),
                days=int(plan.days or 0),
                price=int(plan.price or 0),
            )
        except PartnerBotError:
            plan.is_active = False
            paused += 1
    if paused:
        await session.flush()
    return paused


async def validate_partner_order_allowed(
    session: AsyncSession,
    shop_id: int,
    *,
    panel_id: int | None,
    data_gb: int,
    days: int,
    final_price: int,
    is_trial: bool = False,
    is_renewal: bool = False,
) -> int:
    """Re-validate hold_sales, panel binding, floor pricing (on both buy & renew), and safety caps.

    Returns the floor cost snapshot (0 for non-partner shops).
    """
    cfg = await get_config(session, shop_id)
    if cfg is None:
        return 0
    if cfg.hold_sales:
        raise PartnerBotError("partner_sales_held")

    binding = await binding_for_panel(session, shop_id, panel_id) if panel_id else None
    if panel_id is not None and (binding is None or not binding.is_active):
        raise PartnerBotError("partner_panel_inactive")

    if is_trial:
        if not cfg.allow_trials:
            raise PartnerBotError("partner_trials_disabled")
        return 0

    floor = validate_partner_plan_price(cfg, binding, data_gb=data_gb, days=days, price=final_price)

    # Safety cap 1: max active services (checked on new purchases, not renewals)
    if not is_renewal and cfg.max_active_services > 0:
        active_count = int(
            await session.scalar(
                select(func.count(Service.id)).where(
                    Service.shop_id == shop_id,
                    Service.status.in_([ServiceStatus.ACTIVE, ServiceStatus.ON_HOLD]),
                )
            )
            or 0
        )
        if active_count >= cfg.max_active_services:
            raise PartnerBotError("partner_service_cap_reached", cap=cfg.max_active_services)

    # Safety cap 2: rolling 24h sold GB cap
    if cfg.daily_gb_cap > 0 and data_gb > 0:
        since = utcnow() - timedelta(days=1)
        sold_24h = int(
            await session.scalar(
                select(func.coalesce(func.sum(PartnerOrderLedger.data_gb), 0)).where(
                    PartnerOrderLedger.shop_id == shop_id,
                    PartnerOrderLedger.status == "earned",
                    PartnerOrderLedger.created_at >= since,
                )
            )
            or 0
        )
        if sold_24h + data_gb > cfg.daily_gb_cap:
            raise PartnerBotError("partner_daily_gb_cap_reached", cap=cfg.daily_gb_cap)

    return floor


async def record_partner_order(
    session: AsyncSession,
    order: Order,
    *,
    panel_id: int | None = None,
    data_gb: int = 0,
    days: int = 0,
) -> PartnerOrderLedger | None:
    """Record an immutable financial snapshot for a completed partner-bot order (idempotent)."""
    cfg = await get_config(session, order.shop_id)
    if cfg is None:
        return None
    existing = await session.scalar(select(PartnerOrderLedger).where(PartnerOrderLedger.order_id == order.id))
    if existing is not None:
        return existing

    # Resolve plan metrics if not explicitly passed
    if order.plan_id and (data_gb == 0 and days == 0):
        plan = await session.get(Plan, order.plan_id)
        if plan is not None:
            data_gb = int(plan.data_gb or 0)
            days = int(plan.days or 0)
            if panel_id is None:
                panel_id = plan.panel_id

    binding = await binding_for_panel(session, order.shop_id, panel_id) if panel_id else None
    try:
        floor = calculate_floor_price(cfg, binding, data_gb=data_gb, days=days)
    except PartnerBotError:
        min_gb, min_day = effective_floor_rates(cfg, binding)
        floor = max(0, data_gb) * min_gb + max(0, days) * min_day

    sale = max(0, int(order.amount or 0))
    kind_str = str(order.kind.value if hasattr(order.kind, "value") else order.kind)
    month_cutoff = utcnow() - timedelta(days=30)
    monthly_sales = int(
        await session.scalar(
            select(func.coalesce(func.sum(PartnerOrderLedger.sale_amount), 0)).where(
                PartnerOrderLedger.shop_id == order.shop_id,
                PartnerOrderLedger.status == "earned",
                PartnerOrderLedger.created_at >= month_cutoff,
            )
        )
        or 0
    )
    applied_pct = resolve_commission_percent(
        cfg, order_kind=kind_str, monthly_gross_sales=monthly_sales + sale
    )
    share = calculate_partner_share(
        sale_amount=sale,
        floor_cost=floor,
        mode=cfg.commission_mode,
        commission_percent=applied_pct,
    )
    hold_days = max(0, int(getattr(cfg, "settlement_hold_days", 0) or 0))
    entry = PartnerOrderLedger(
        parent_shop_id=cfg.parent_shop_id,
        shop_id=order.shop_id,
        order_id=order.id,
        panel_id=panel_id,
        order_kind=kind_str,
        sale_amount=sale,
        floor_cost=floor,
        data_gb=max(0, int(data_gb)),
        days=max(0, int(days)),
        commission_mode=cfg.commission_mode,
        commission_percent=applied_pct,
        partner_share=share,
        matures_at=utcnow() + timedelta(days=hold_days),
        status="earned",
    )
    session.add(entry)
    await session.flush()
    return entry


async def reverse_partner_order(session: AsyncSession, order_id: int) -> bool:
    """Reverse partner commission when an order is refunded or cancelled."""
    entry = await session.scalar(
        select(PartnerOrderLedger).where(
            PartnerOrderLedger.order_id == order_id,
            PartnerOrderLedger.status == "earned",
        )
    )
    if entry is None:
        return False
    entry.status = "reversed"
    entry.reversed_at = utcnow()
    await session.flush()
    return True


async def record_manual_payout(
    session: AsyncSession,
    *,
    parent_shop_id: int,
    shop_id: int,
    amount: int,
    method: str = "manual",
    reference: str = "",
    note: str = "",
    staff_id: int | None = None,
) -> PartnerPayout:
    if amount <= 0:
        raise PartnerBotError("invalid_payout_amount")
    row = PartnerPayout(
        parent_shop_id=parent_shop_id,
        shop_id=shop_id,
        amount=int(amount),
        method=(method or "manual")[:24],
        reference=reference.strip()[:128],
        note=note.strip()[:1000],
        staff_id=staff_id,
    )
    session.add(row)
    await session.flush()
    return row


async def financial_summary(session: AsyncSession, shop_id: int) -> dict[str, Any]:
    """Compute live earned/settled/remaining report for both parent and partner."""
    earned_row = (
        await session.execute(
            select(
                func.count(PartnerOrderLedger.id),
                func.coalesce(func.sum(PartnerOrderLedger.data_gb), 0),
                func.coalesce(func.sum(PartnerOrderLedger.sale_amount), 0),
                func.coalesce(func.sum(PartnerOrderLedger.floor_cost), 0),
                func.coalesce(func.sum(PartnerOrderLedger.partner_share), 0),
            ).where(
                PartnerOrderLedger.shop_id == shop_id,
                PartnerOrderLedger.status == "earned",
            )
        )
    ).one()
    reversed_share = int(
        await session.scalar(
            select(func.coalesce(func.sum(PartnerOrderLedger.partner_share), 0)).where(
                PartnerOrderLedger.shop_id == shop_id,
                PartnerOrderLedger.status == "reversed",
            )
        )
        or 0
    )
    settled_total = int(
        await session.scalar(
            select(func.coalesce(func.sum(PartnerPayout.amount), 0)).where(PartnerPayout.shop_id == shop_id)
        )
        or 0
    )
    now = utcnow()
    matured_share = int(
        await session.scalar(
            select(func.coalesce(func.sum(PartnerOrderLedger.partner_share), 0)).where(
                PartnerOrderLedger.shop_id == shop_id,
                PartnerOrderLedger.status == "earned",
                PartnerOrderLedger.matures_at <= now,
            )
        )
        or 0
    )
    earned_share = int(earned_row[4] or 0)
    pending_share = max(0, earned_share - matured_share)
    return {
        "sold_orders": int(earned_row[0] or 0),
        "sold_gb": int(earned_row[1] or 0),
        "gross_sales": int(earned_row[2] or 0),
        "floor_total": int(earned_row[3] or 0),
        "earned_share": earned_share,
        "pending_share": pending_share,
        "available_share": matured_share,
        "reversed_share": reversed_share,
        "settled_total": settled_total,
        "remaining_payable": max(0, matured_share - settled_total),
        "remaining_balance": max(0, earned_share - settled_total),
    }


async def bind_panel_to_partner(
    session: AsyncSession,
    *,
    partner_shop: Shop,
    parent_panel: Panel,
    role_id: int | None = None,
    allowed_group_ids: list[str] | None = None,
    min_price_per_gb_override: int | None = None,
    min_price_per_day_override: int | None = None,
    data_limit_bytes: int = 0,
    max_users: int | None = None,
    auto_provision: bool = True,
) -> PartnerPanelBinding:
    """Bind a parent panel to a partner bot.

    On PasarGuard / Marzban / Marzneshin, automatically provisions an isolated hidden admin
    account on the panel so all partner users live under their own panel admin, and the
    credentials are NEVER shown to the partner.
    """
    from paurubot.core.panel_accounts import new_password
    from paurubot.panels import PanelError, driver_for
    from paurubot.security import secretbox

    existing = await session.scalar(
        select(PartnerPanelBinding).where(
            PartnerPanelBinding.shop_id == partner_shop.id,
            PartnerPanelBinding.parent_panel_id == parent_panel.id,
        )
    )
    if existing is not None:
        raise PartnerBotError("partner_panel_already_bound")

    cleaned_groups = [str(g).strip() for g in (allowed_group_ids or []) if str(g).strip()]
    child_panel: Panel | None = None
    admin_username: str | None = None
    provision_mode = "shared_fallback"

    if auto_provision and parent_panel.kind in AUTO_ADMIN_KINDS:
        driver = await driver_for(parent_panel)
        if hasattr(driver, "create_admin"):
            admin_username = f"pb_p{partner_shop.id}_{secrets.token_hex(3)}"
            admin_password = new_password()
            try:
                if parent_panel.kind == PanelKind.PASARGUARD:
                    if not role_id:
                        raise PartnerBotError("partner_role_id_required")
                    await driver.create_admin(
                        admin_username,
                        admin_password,
                        role_id=int(role_id),
                        data_limit=max(0, int(data_limit_bytes or 0)),
                        max_users=max_users,
                        telegram_id=None,
                        note=f"PauruBot Partner Shop #{partner_shop.id}",
                    )
                else:
                    # Marzban / Marzneshin non-sudo admin
                    await driver.create_admin(
                        admin_username,
                        admin_password,
                        is_sudo=False,
                        note=f"PauruBot Partner Shop #{partner_shop.id}",
                    )
            except PanelError as exc:
                raise PartnerBotError("partner_auto_admin_failed", detail=str(exc)) from exc

            child_opts = dict(parent_panel.options or {})
            child_opts["partner_managed"] = True
            if cleaned_groups:
                child_opts["allowed_group_ids"] = cleaned_groups
            child_panel = Panel(
                shop_id=partner_shop.id,
                name=parent_panel.name,
                kind=parent_panel.kind,
                base_url=parent_panel.base_url,
                username=admin_username,
                password_enc=secretbox.encrypt("panel", admin_password),
                tls_cert_pem=parent_panel.tls_cert_pem,
                allow_private_address=parent_panel.allow_private_address,
                username_method=UsernameMethod.RANDOM,
                username_prefix=f"p{partner_shop.id}_",
                options=child_opts,
                is_active=True,
            )
            session.add(child_panel)
            await session.flush()
            provision_mode = "auto_admin"

    binding = PartnerPanelBinding(
        shop_id=partner_shop.id,
        parent_panel_id=parent_panel.id,
        child_panel_id=child_panel.id if child_panel is not None else None,
        provision_mode=provision_mode,
        panel_admin_username=admin_username,
        role_id=role_id,
        allowed_group_ids=cleaned_groups,
        min_price_per_gb_override=min_price_per_gb_override,
        min_price_per_day_override=min_price_per_day_override,
        data_limit_bytes=max(0, int(data_limit_bytes or 0)),
        max_users=max_users,
        is_active=True,
    )
    session.add(binding)
    await session.flush()
    return binding


async def disable_panel_binding(session: AsyncSession, binding: PartnerPanelBinding) -> None:
    """Safely disable a partner panel binding (and its auto-created panel admin) without deleting users."""
    from paurubot.panels import PanelError, driver_for

    binding.is_active = False
    if binding.child_panel_id:
        child = await session.get(Panel, binding.child_panel_id)
        if child is not None:
            child.is_active = False
        await session.execute(
            update(Plan)
            .where(Plan.shop_id == binding.shop_id, Plan.panel_id == binding.child_panel_id)
            .values(is_active=False)
        )
    else:
        await session.execute(
            update(Plan)
            .where(Plan.shop_id == binding.shop_id, Plan.panel_id == binding.parent_panel_id)
            .values(is_active=False)
        )

    if binding.provision_mode == "auto_admin" and binding.panel_admin_username:
        parent_panel = await session.get(Panel, binding.parent_panel_id)
        if parent_panel is not None:
            try:
                driver = await driver_for(parent_panel)
                if hasattr(driver, "modify_admin"):
                    await driver.modify_admin(binding.panel_admin_username, status="disabled")
            except PanelError:
                pass
    await session.flush()


async def create_partner_bot(
    session: AsyncSession,
    *,
    parent_shop: Shop,
    customer: Customer,
    token: str,
    title: str = "",
    commission_mode: str = "percent",
    commission_percent: int = 20,
    min_price_per_gb: int = 0,
    min_price_per_day: int = 0,
    allow_unlimited_gb: bool = False,
    min_unlimited_gb_price: int = 0,
    allow_unlimited_days: bool = False,
    min_unlimited_days_price: int = 0,
    allowed_gateways: list[str] | None = None,
    gateway_overrides: dict[str, Any] | None = None,
    allow_trials: bool = False,
    trial_max_gb: int = 1,
    trial_max_days: int = 1,
    trial_max_daily: int = 10,
    allow_discounts: bool = False,
    max_active_services: int = 0,
    daily_gb_cap: int = 0,
    preset_id: int | None = None,
    renewal_commission_percent: int | None = None,
    commission_tiers: list[dict[str, Any]] | None = None,
    settlement_hold_days: int = 3,
    min_payout_amount: int = 100_000,
    trial_ratio_min_trials: int = 20,
    trial_ratio_max_per_sale: int = 15,
    watermark_text: str = "",
    panel_quota_warn_pct: int = 80,
    verify_token: bool = True,
) -> tuple[Shop, PartnerBotConfig]:
    """Create a partner own-bot for ANY customer (no PasarGuard PanelAccount required)."""
    from paurubot.auth.staff import create_staff
    from paurubot.config import get_settings
    from paurubot.core import resale
    from paurubot.notifications.telegram import bot_id_of, forget_shop_bot
    from paurubot.security import secretbox

    if parent_shop.parent_id is not None:
        raise PartnerBotError("only_main_shop_can_create_partners")
    if commission_mode not in COMMISSION_MODES:
        raise PartnerBotError("invalid_commission_mode")

    token = token.strip()
    if not re.match(resale.TOKEN_SHAPE, token):
        raise PartnerBotError("bot_token_invalid")
    if bot_id_of(token) == bot_id_of(get_settings().bot_token.get_secret_value()):
        raise PartnerBotError("bot_token_is_main")

    if verify_token:
        try:
            bot_id, username = await resale.bot_identity(token)
        except resale.ResaleError as exc:
            raise PartnerBotError(exc.key) from exc
    else:
        fallback_id = bot_id_of(token)
        if fallback_id is None:
            raise PartnerBotError("bot_token_invalid")
        bot_id = fallback_id
        username = title.strip() or f"partner_{bot_id}"

    taken = await session.scalar(select(Shop).where(Shop.bot_user_id == bot_id))
    if taken is not None:
        raise PartnerBotError("bot_token_in_use")

    existing_cfg = await session.scalar(
        select(PartnerBotConfig).where(
            PartnerBotConfig.parent_shop_id == parent_shop.id,
            PartnerBotConfig.customer_id == customer.id,
        )
    )
    if existing_cfg is not None:
        raise PartnerBotError("customer_already_has_partner_bot")

    shop = Shop(
        parent_id=parent_shop.id,
        title=title.strip()[:96] or username,
        currency=parent_shop.currency,
        default_locale=parent_shop.default_locale,
        status=ShopStatus.ACTIVE,
        bot_token_enc=secretbox.encrypt("bot-token", token),
        bot_user_id=bot_id,
        bot_username=username,
        own_mode=PARTNER_MODE,
        own_owner_customer_id=customer.id,
    )
    session.add(shop)
    await session.flush()
    await shop_settings.set_many(session, shop.id, PARTNER_STARTING_SETTINGS)

    cfg = PartnerBotConfig(
        parent_shop_id=parent_shop.id,
        shop_id=shop.id,
        customer_id=customer.id,
        commission_mode=commission_mode,
        commission_percent=max(0, min(100, int(commission_percent))),
        min_price_per_gb=max(0, int(min_price_per_gb)),
        min_price_per_day=max(0, int(min_price_per_day)),
        allow_unlimited_gb=bool(allow_unlimited_gb),
        min_unlimited_gb_price=max(0, int(min_unlimited_gb_price)),
        allow_unlimited_days=bool(allow_unlimited_days),
        min_unlimited_days_price=max(0, int(min_unlimited_days_price)),
        allowed_gateways=sanitize_allowed_gateways(allowed_gateways),
        gateway_overrides=sanitize_gateway_overrides(allowed_gateways, gateway_overrides),
        allow_trials=bool(allow_trials),
        trial_max_gb=max(1, int(trial_max_gb)),
        trial_max_days=max(1, int(trial_max_days)),
        trial_max_daily=max(0, int(trial_max_daily)),
        allow_discounts=bool(allow_discounts),
        preset_id=preset_id,
        renewal_commission_percent=(
            max(0, min(100, int(renewal_commission_percent)))
            if renewal_commission_percent is not None
            else None
        ),
        commission_tiers=sanitize_commission_tiers(commission_tiers),
        settlement_hold_days=max(0, min(60, int(settlement_hold_days))),
        min_payout_amount=max(0, int(min_payout_amount)),
        payout_destination={},
        trial_ratio_min_trials=max(0, int(trial_ratio_min_trials)),
        trial_ratio_max_per_sale=max(0, int(trial_ratio_max_per_sale)),
        trial_auto_paused=False,
        watermark_text=(watermark_text or "").strip()[:200],
        panel_quota_warn_pct=max(50, min(99, int(panel_quota_warn_pct or 80))),
        max_active_services=max(0, int(max_active_services)),
        daily_gb_cap=max(0, int(daily_gb_cap)),
        hold_sales=False,
    )
    session.add(cfg)
    await session.flush()

    merchant = await session.scalar(
        select(Staff).where(Staff.shop_id == shop.id, Staff.telegram_id == customer.telegram_id)
    )
    if merchant is None:
        await create_staff(
            session,
            shop.id,
            username=f"partner_{customer.telegram_id}",
            password=secrets.token_urlsafe(24),
            role=StaffRole.MERCHANT,
            telegram_id=customer.telegram_id,
        )
    forget_shop_bot(shop.id)
    return shop, cfg
