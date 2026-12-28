"""Partner Network Operations (v0.1.3):
1. Presets (reusable packages: Bronze / Silver / VIP)
2. Starter plan cloning (floor-compliant rounded prices)
3. Trial-to-paid ratio abuse guard
4. Partner payout requests (manual or instant credit to parent-shop wallet)
5. Two-step approval-first Partner Application onboarding (token ONLY after approval)
6. Panel admin quota 80% warning & one-click quota adjustment
7. Safe Offboarding (hold/stop bot, migrate active services/customers, disable panel admins)
8. Watermark branding helper (removable per-bot via `remove_watermark` feature lock)
9. Network Health Leaderboard, Risk Radar & Nightly Digests
10. Partner-owner exclusive broadcasts
11. Direct priority Partner Support Desk tickets
"""

from __future__ import annotations

import logging
from collections.abc import Awaitable, Callable
from contextlib import suppress
from datetime import timedelta
from typing import Any

from sqlalchemy import func, select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core import child_features
from paurubot.core import partner_bots as pb
from paurubot.core import settings as shop_settings
from paurubot.db.base import utcnow
from paurubot.db.models import (
    Customer,
    Panel,
    Plan,
    Service,
    ServiceStatus,
    Shop,
    ShopStatus,
    Ticket,
    TicketStatus,
    TrialGrant,
)
from paurubot.db.models.partner import (
    PartnerApplication,
    PartnerBotConfig,
    PartnerOrderLedger,
    PartnerPanelBinding,
    PartnerPayout,
    PartnerPayoutRequest,
    PartnerPreset,
    PartnerTicket,
    PartnerTicketMessage,
)
from paurubot.native import core as native

log = logging.getLogger(__name__)


class NetworkError(Exception):
    def __init__(self, key: str, detail: dict[str, Any] | None = None) -> None:
        super().__init__(key)
        self.key = key
        self.detail = detail or {}


# ============================================================================
# 1. WATERMARK BRANDING HELPER
# ============================================================================


def append_watermark(text: str, watermark_text: str, *, removed: bool = False) -> str:
    """Append parent branding footer to child-bot text unless unlocked via `remove_watermark`."""
    wm = (watermark_text or "").strip()
    if removed or not wm:
        return text
    if wm in text:
        return text
    return f"{text}\n\n{wm}" if text else wm


async def child_watermark(
    session: AsyncSession, shop_id: int, *, features: dict[str, bool] | None = None
) -> str:
    """Return active watermark text for a child shop, or empty string if VIP-unlocked or none."""
    if features is None:
        features = await child_features.effective_for_shop_id(session, shop_id)
    if features.get("remove_watermark", True):
        return ""
    cfg = await pb.get_config(session, shop_id)
    if cfg is not None and (cfg.watermark_text or "").strip():
        return cfg.watermark_text.strip()
    return ""


# ============================================================================
# 2. STARTER PLAN CLONING (1-CLICK FLOOR-COMPLIANT CATALOG)
# ============================================================================


def compute_starter_price(floor_price: int, parent_price: int, markup_pct: int) -> int:
    """Calculate floor-compliant rounded starter plan price (nearest 1,000 Toman)."""
    if native is not None:
        with suppress(OverflowError):
            return int(
                native.partner_starter(int(floor_price or 0), int(parent_price or 0), int(markup_pct or 0))
            )
    pct = max(0, min(500, int(markup_pct or 0)))
    base = max(int(floor_price or 0), 0)
    with_markup = (base * (100 + pct)) // 100
    target = max(base, with_markup, int(parent_price or 0) if base == 0 else with_markup)
    if target <= 0:
        return 0
    # Round UP to nearest 1,000 Toman so it NEVER dips below floor_price.
    return ((target + 999) // 1000) * 1000


async def clone_starter_plans(
    session: AsyncSession,
    *,
    parent_shop_id: int,
    child_shop_id: int,
    markup_pct: int = 20,
    limit: int = 25,
) -> list[Plan]:
    """Clone active parent plans matching the partner's bound panels with floor-safe prices."""
    cfg = await pb.get_config(session, child_shop_id)
    if cfg is None:
        raise NetworkError("partner_not_found")
    bindings = await pb.list_bindings(session, child_shop_id, active_only=True)
    if not bindings:
        return []
    binding_by_parent = {b.parent_panel_id: b for b in bindings if b.child_panel_id}
    if not binding_by_parent:
        return []

    existing_titles = set(await session.scalars(select(Plan.title).where(Plan.shop_id == child_shop_id)))
    parent_plans = list(
        await session.scalars(
            select(Plan)
            .where(
                Plan.shop_id == parent_shop_id,
                Plan.is_active.is_(True),
                Plan.panel_id.in_(list(binding_by_parent.keys())),
            )
            .order_by(Plan.sort, Plan.id)
            .limit(max(1, min(50, limit)))
        )
    )
    created: list[Plan] = []
    for pplan in parent_plans:
        if pplan.title in existing_titles:
            continue
        if pplan.panel_id is None:
            continue
        binding = binding_by_parent.get(pplan.panel_id)
        if binding is None or not binding.child_panel_id:
            continue
        data_gb = int(pplan.data_gb or 0)
        days = int(pplan.days or 0)
        try:
            floor = pb.calculate_floor_price(cfg, binding, data_gb=data_gb, days=days)
        except pb.PartnerBotError:
            # Skip plans (e.g. unlimited) disallowed by partner's policy.
            continue
        price = compute_starter_price(floor, int(pplan.price or 0), markup_pct)
        if price <= 0:
            continue
        cloned_panel_opts = dict(pplan.panel_options or {})
        if binding.allowed_group_ids:
            cloned_panel_opts["groups"] = list(binding.allowed_group_ids)
        plan = Plan(
            shop_id=child_shop_id,
            panel_id=binding.child_panel_id,
            title=pplan.title[:96],
            description=(pplan.description or "")[:500],
            data_gb=data_gb,
            days=days,
            price=price,
            panel_options=cloned_panel_opts,
            sort=pplan.sort,
            is_active=True,
        )
        session.add(plan)
        existing_titles.add(pplan.title)
        created.append(plan)
    await session.flush()
    return created


# ============================================================================
# 3. TRIAL-TO-PAID RATIO ABUSE GUARD
# ============================================================================


def evaluate_trial_ratio(
    *,
    trials_count: int,
    paid_orders_count: int,
    min_trials: int,
    max_trials_per_sale: int,
) -> tuple[bool, float]:
    """Return `(should_pause, ratio)`. Pure function for deterministic unit testing."""
    t_cnt = max(0, int(trials_count))
    p_cnt = max(0, int(paid_orders_count))
    min_t = max(0, int(min_trials))
    max_r = max(0, int(max_trials_per_sale))
    ratio = round(t_cnt / max(1, p_cnt), 2)
    if native is not None:
        with suppress(OverflowError):
            return bool(native.partner_pause(t_cnt, p_cnt, min_t, max_r)), ratio
    if min_t <= 0 or max_r <= 0:
        return False, ratio
    should_pause = t_cnt >= min_t and (t_cnt > max(1, p_cnt) * max_r)
    return should_pause, ratio


async def check_trial_ratio_guard(session: AsyncSession, shop_id: int) -> dict[str, Any] | None:
    """Inspect a partner bot's 30-day trial-to-paid ratio; auto-pause trials if abusive."""
    cfg = await pb.get_config(session, shop_id)
    if cfg is None or not cfg.allow_trials or cfg.trial_auto_paused:
        return None
    cutoff = utcnow() - timedelta(days=30)
    trials_count = int(
        await session.scalar(
            select(func.count(TrialGrant.id)).where(
                TrialGrant.shop_id == shop_id,
                TrialGrant.created_at >= cutoff,
            )
        )
        or 0
    )
    paid_count = int(
        await session.scalar(
            select(func.count(PartnerOrderLedger.id)).where(
                PartnerOrderLedger.shop_id == shop_id,
                PartnerOrderLedger.status == "earned",
                PartnerOrderLedger.created_at >= cutoff,
            )
        )
        or 0
    )
    should_pause, ratio = evaluate_trial_ratio(
        trials_count=trials_count,
        paid_orders_count=paid_count,
        min_trials=cfg.trial_ratio_min_trials,
        max_trials_per_sale=cfg.trial_ratio_max_per_sale,
    )
    if not should_pause:
        return None
    cfg.trial_auto_paused = True
    cfg.allow_trials = False
    await shop_settings.set_many(session, shop_id, {"trial_enabled": False})
    await session.flush()
    return {
        "shop_id": shop_id,
        "trials_30d": trials_count,
        "paid_30d": paid_count,
        "ratio": ratio,
    }


# ============================================================================
# 4. PARTNER PRESETS (PACKAGES: BRONZE / SILVER / VIP)
# ============================================================================


def serialize_preset(p: PartnerPreset) -> dict[str, Any]:
    return {
        "id": p.id,
        "name": p.name,
        "description": p.description,
        "commission_mode": p.commission_mode,
        "commission_percent": p.commission_percent,
        "renewal_commission_percent": p.renewal_commission_percent,
        "commission_tiers": list(p.commission_tiers or []),
        "settlement_hold_days": p.settlement_hold_days,
        "min_payout_amount": p.min_payout_amount,
        "min_price_per_gb": p.min_price_per_gb,
        "min_price_per_day": p.min_price_per_day,
        "allow_unlimited_gb": p.allow_unlimited_gb,
        "min_unlimited_gb_price": p.min_unlimited_gb_price,
        "allow_unlimited_days": p.allow_unlimited_days,
        "min_unlimited_days_price": p.min_unlimited_days_price,
        "allowed_gateways": list(p.allowed_gateways or []),
        "allow_trials": p.allow_trials,
        "trial_max_gb": p.trial_max_gb,
        "trial_max_days": p.trial_max_days,
        "trial_max_daily": p.trial_max_daily,
        "trial_ratio_min_trials": p.trial_ratio_min_trials,
        "trial_ratio_max_per_sale": p.trial_ratio_max_per_sale,
        "allow_discounts": p.allow_discounts,
        "max_active_services": p.max_active_services,
        "daily_gb_cap": p.daily_gb_cap,
        "watermark_text": p.watermark_text,
        "panels": list(p.panels or []),
        "feature_overrides": dict(p.feature_overrides or {}),
        "clone_starter_plans": p.clone_starter_plans,
        "starter_plan_markup_pct": p.starter_plan_markup_pct,
    }


async def apply_preset_to_partner(
    session: AsyncSession,
    *,
    preset: PartnerPreset,
    shop: Shop,
    cfg: PartnerBotConfig,
    provision_panels: bool = True,
    clone_plans: bool | None = None,
) -> dict[str, Any]:
    """Apply a PartnerPreset's policy, feature locks, panels, and starter plans to a partner bot."""
    cfg.preset_id = preset.id
    cfg.commission_mode = preset.commission_mode
    cfg.commission_percent = preset.commission_percent
    cfg.renewal_commission_percent = preset.renewal_commission_percent
    cfg.commission_tiers = pb.sanitize_commission_tiers(preset.commission_tiers)
    cfg.settlement_hold_days = preset.settlement_hold_days
    cfg.min_payout_amount = preset.min_payout_amount
    cfg.min_price_per_gb = preset.min_price_per_gb
    cfg.min_price_per_day = preset.min_price_per_day
    cfg.allow_unlimited_gb = preset.allow_unlimited_gb
    cfg.min_unlimited_gb_price = preset.min_unlimited_gb_price
    cfg.allow_unlimited_days = preset.allow_unlimited_days
    cfg.min_unlimited_days_price = preset.min_unlimited_days_price
    cfg.allowed_gateways = pb.sanitize_allowed_gateways(preset.allowed_gateways)
    cfg.allow_trials = preset.allow_trials
    cfg.trial_max_gb = preset.trial_max_gb
    cfg.trial_max_days = preset.trial_max_days
    cfg.trial_max_daily = preset.trial_max_daily
    cfg.trial_ratio_min_trials = preset.trial_ratio_min_trials
    cfg.trial_ratio_max_per_sale = preset.trial_ratio_max_per_sale
    cfg.allow_discounts = preset.allow_discounts
    cfg.max_active_services = preset.max_active_services
    cfg.daily_gb_cap = preset.daily_gb_cap
    cfg.watermark_text = preset.watermark_text
    await session.flush()

    if preset.feature_overrides:
        await child_features.save_overrides(session, shop.id, dict(preset.feature_overrides))

    bound_count = 0
    if provision_panels and preset.panels:
        existing_parent_ids = {
            b.parent_panel_id for b in await pb.list_bindings(session, shop.id, active_only=False)
        }
        for spec in preset.panels:
            if not isinstance(spec, dict) or not spec.get("parent_panel_id"):
                continue
            pid = int(spec["parent_panel_id"])
            if pid in existing_parent_ids:
                continue
            parent_panel = await session.get(Panel, pid)
            if parent_panel is None or parent_panel.shop_id != preset.parent_shop_id:
                continue
            try:
                await pb.bind_panel_to_partner(
                    session,
                    partner_shop=shop,
                    parent_panel=parent_panel,
                    role_id=spec.get("role_id"),
                    allowed_group_ids=list(spec.get("allowed_group_ids") or []),
                    min_price_per_gb_override=spec.get("min_price_per_gb_override"),
                    min_price_per_day_override=spec.get("min_price_per_day_override"),
                    data_limit_bytes=int(spec.get("data_limit_bytes") or 0),
                    max_users=spec.get("max_users"),
                    auto_provision=bool(spec.get("auto_provision", True)),
                )
                bound_count += 1
            except pb.PartnerBotError as exc:
                log.warning("preset panel bind skipped (panel=%s): %s", pid, exc.key)

    paused_plans = await pb.enforce_floor_on_plans(session, shop.id, cfg)
    cloned_count = 0
    should_clone = preset.clone_starter_plans if clone_plans is None else clone_plans
    if should_clone:
        cloned = await clone_starter_plans(
            session,
            parent_shop_id=preset.parent_shop_id,
            child_shop_id=shop.id,
            markup_pct=preset.starter_plan_markup_pct,
        )
        cloned_count = len(cloned)
    return {
        "bound_panels": bound_count,
        "paused_plans": paused_plans,
        "cloned_plans": cloned_count,
    }


# ============================================================================
# 5. PARTNER PAYOUT REQUESTS (MANUAL OR CREDIT TO PARENT WALLET)
# ============================================================================


async def submit_payout_request(
    session: AsyncSession,
    *,
    shop_id: int,
    customer_id: int,
    amount: int,
    method: str = "card",
    destination: str = "",
    holder_name: str = "",
) -> PartnerPayoutRequest:
    cfg = await pb.get_config(session, shop_id)
    if cfg is None:
        raise NetworkError("partner_not_found")
    if method not in {"card", "sheba", "usdt", "parent_wallet"}:
        raise NetworkError("invalid_payout_method")
    summary = await pb.financial_summary(session, shop_id)
    pending_requested = int(
        await session.scalar(
            select(func.coalesce(func.sum(PartnerPayoutRequest.amount), 0)).where(
                PartnerPayoutRequest.shop_id == shop_id,
                PartnerPayoutRequest.status == "pending",
            )
        )
        or 0
    )
    available_now = max(0, int(summary["remaining_payable"]) - pending_requested)
    if amount <= 0 or amount < int(cfg.min_payout_amount or 0):
        raise NetworkError("payout_below_minimum", {"min_amount": int(cfg.min_payout_amount or 0)})
    if amount > available_now:
        raise NetworkError("payout_exceeds_available", {"available": available_now})
    dest = (destination or (cfg.payout_destination or {}).get("value") or "").strip()[:160]
    holder = (holder_name or (cfg.payout_destination or {}).get("holder") or "").strip()[:96]
    if method != "parent_wallet" and not dest:
        raise NetworkError("payout_destination_required")
    req = PartnerPayoutRequest(
        parent_shop_id=cfg.parent_shop_id,
        shop_id=shop_id,
        customer_id=customer_id,
        amount=int(amount),
        method=method,
        destination=dest,
        holder_name=holder,
        status="pending",
    )
    session.add(req)
    await session.flush()
    return req


async def approve_payout_request(
    session: AsyncSession,
    req: PartnerPayoutRequest,
    *,
    staff_id: int | None,
    reference: str = "",
    admin_note: str = "",
    credit_to_parent_wallet: bool = False,
) -> tuple[PartnerPayoutRequest, PartnerPayout]:
    if req.status != "pending":
        raise NetworkError("payout_request_not_pending")
    use_wallet = credit_to_parent_wallet or req.method == "parent_wallet"
    method = "parent_wallet" if use_wallet else req.method
    payout = await pb.record_manual_payout(
        session,
        parent_shop_id=req.parent_shop_id,
        shop_id=req.shop_id,
        amount=req.amount,
        method=method,
        reference=reference or (f"wallet:req:{req.id}" if use_wallet else ""),
        note=admin_note,
        staff_id=staff_id,
    )
    if use_wallet:
        from paurubot.ledger import wallet

        cfg = await pb.get_config(session, req.shop_id)
        target_customer_id = cfg.customer_id if cfg is not None else req.customer_id
        customer = await session.get(Customer, target_customer_id)
        if customer is None:
            raise NetworkError("customer_not_found")
        await wallet.commission(
            session,
            req.parent_shop_id,
            customer.id,
            int(req.amount),
            key=f"partner_payout:{payout.id}",
            memo=f"Partner settlement #{req.id}",
        )
    req.status = "paid"
    req.payout_id = payout.id
    req.reference = payout.reference
    req.admin_note = (admin_note or "").strip()[:1000]
    req.reviewed_by_staff_id = staff_id
    req.reviewed_at = utcnow()
    await session.flush()
    return req, payout


async def reject_payout_request(
    session: AsyncSession,
    req: PartnerPayoutRequest,
    *,
    staff_id: int | None,
    admin_note: str = "",
) -> PartnerPayoutRequest:
    if req.status != "pending":
        raise NetworkError("payout_request_not_pending")
    req.status = "rejected"
    req.admin_note = (admin_note or "").strip()[:1000]
    req.reviewed_by_staff_id = staff_id
    req.reviewed_at = utcnow()
    await session.flush()
    return req


# ============================================================================
# 6. APPROVAL-FIRST PARTNER APPLICATION FLOW (TOKEN ONLY AFTER APPROVAL!)
# ============================================================================


async def submit_partner_application(
    session: AsyncSession,
    *,
    parent_shop_id: int,
    customer_id: int,
    contact_info: str = "",
    channel_or_brand: str = "",
    expected_monthly_sales: str = "",
    note: str = "",
) -> PartnerApplication:
    """Step 1: Customer requests partnership WITHOUT sending a bot token yet."""
    contact_info = (contact_info or "").strip()
    channel_or_brand = (channel_or_brand or "").strip()
    expected_monthly_sales = (expected_monthly_sales or "").strip()
    if len(contact_info) < 2 or len(channel_or_brand) < 2 or not expected_monthly_sales:
        raise NetworkError("application_fields_required")
    existing_cfg = await session.scalar(
        select(PartnerBotConfig).where(
            PartnerBotConfig.parent_shop_id == parent_shop_id,
            PartnerBotConfig.customer_id == customer_id,
        )
    )
    if existing_cfg is not None:
        raise NetworkError("already_partner")
    active_app = await session.scalar(
        select(PartnerApplication).where(
            PartnerApplication.parent_shop_id == parent_shop_id,
            PartnerApplication.customer_id == customer_id,
            PartnerApplication.status.in_(("pending", "approved")),
        )
    )
    if active_app is not None:
        raise NetworkError("application_already_open")
    app = PartnerApplication(
        parent_shop_id=parent_shop_id,
        customer_id=customer_id,
        status="pending",
        contact_info=(contact_info or "").strip()[:160],
        channel_or_brand=(channel_or_brand or "").strip()[:160],
        expected_monthly_sales=(expected_monthly_sales or "").strip()[:96],
        note=(note or "").strip()[:2000],
        approved_config={},
    )
    session.add(app)
    await session.flush()
    return app


async def approve_partner_application(
    session: AsyncSession,
    app: PartnerApplication,
    *,
    staff_id: int | None,
    preset_id: int | None = None,
    approved_config: dict[str, Any] | None = None,
    admin_note: str = "",
) -> PartnerApplication:
    """Step 2 (Parent): Approve application & unlock token/title submission for this customer."""
    if app.status != "pending":
        raise NetworkError("application_not_pending")
    if preset_id is not None:
        preset = await session.get(PartnerPreset, preset_id)
        if preset is None or preset.parent_shop_id != app.parent_shop_id:
            raise NetworkError("preset_not_found")
    app.status = "approved"
    app.preset_id = preset_id
    app.approved_config = dict(approved_config or {})
    app.admin_note = (admin_note or "").strip()[:1000]
    app.reviewed_by_staff_id = staff_id
    app.reviewed_at = utcnow()
    await session.flush()
    return app


async def reject_partner_application(
    session: AsyncSession,
    app: PartnerApplication,
    *,
    staff_id: int | None,
    admin_note: str = "",
) -> PartnerApplication:
    if app.status not in {"pending", "approved"}:
        raise NetworkError("application_not_reviewable")
    app.status = "rejected"
    app.admin_note = (admin_note or "").strip()[:1000]
    app.reviewed_by_staff_id = staff_id
    app.reviewed_at = utcnow()
    await session.flush()
    return app


async def complete_partner_application(
    session: AsyncSession,
    app: PartnerApplication,
    *,
    token: str,
    title: str = "",
    verify_token: bool = True,
    on_step: Callable[[str, str], Awaitable[None]] | None = None,
) -> tuple[Shop, PartnerBotConfig, dict[str, Any]]:
    """Step 3 (Approved customer ONLY): Submit BotFather token & title to auto-provision bot."""
    if app.status != "approved":
        raise NetworkError("application_not_approved")
    parent_shop = await session.get(Shop, app.parent_shop_id)
    customer = await session.get(Customer, app.customer_id)
    if parent_shop is None or customer is None:
        raise NetworkError("parent_or_customer_missing")

    preset = await session.get(PartnerPreset, app.preset_id) if app.preset_id else None
    ov = app.approved_config or {}
    if on_step is not None:
        await on_step("token", "running")
    shop, cfg = await pb.create_partner_bot(
        session,
        parent_shop=parent_shop,
        customer=customer,
        token=token,
        title=title or app.channel_or_brand or customer.staff_label,
        commission_mode=ov.get("commission_mode", preset.commission_mode if preset else "percent"),
        commission_percent=int(ov.get("commission_percent", preset.commission_percent if preset else 20)),
        renewal_commission_percent=ov.get(
            "renewal_commission_percent", preset.renewal_commission_percent if preset else None
        ),
        commission_tiers=ov.get("commission_tiers", preset.commission_tiers if preset else []),
        settlement_hold_days=int(
            ov.get("settlement_hold_days", preset.settlement_hold_days if preset else 3)
        ),
        min_payout_amount=int(ov.get("min_payout_amount", preset.min_payout_amount if preset else 100_000)),
        min_price_per_gb=int(ov.get("min_price_per_gb", preset.min_price_per_gb if preset else 0)),
        min_price_per_day=int(ov.get("min_price_per_day", preset.min_price_per_day if preset else 0)),
        allow_unlimited_gb=bool(ov.get("allow_unlimited_gb", preset.allow_unlimited_gb if preset else False)),
        min_unlimited_gb_price=int(
            ov.get("min_unlimited_gb_price", preset.min_unlimited_gb_price if preset else 0)
        ),
        allow_unlimited_days=bool(
            ov.get("allow_unlimited_days", preset.allow_unlimited_days if preset else False)
        ),
        min_unlimited_days_price=int(
            ov.get("min_unlimited_days_price", preset.min_unlimited_days_price if preset else 0)
        ),
        allowed_gateways=ov.get("allowed_gateways", preset.allowed_gateways if preset else []),
        allow_trials=bool(ov.get("allow_trials", preset.allow_trials if preset else False)),
        trial_max_gb=int(ov.get("trial_max_gb", preset.trial_max_gb if preset else 1)),
        trial_max_days=int(ov.get("trial_max_days", preset.trial_max_days if preset else 1)),
        trial_max_daily=int(ov.get("trial_max_daily", preset.trial_max_daily if preset else 10)),
        trial_ratio_min_trials=int(
            ov.get("trial_ratio_min_trials", preset.trial_ratio_min_trials if preset else 20)
        ),
        trial_ratio_max_per_sale=int(
            ov.get("trial_ratio_max_per_sale", preset.trial_ratio_max_per_sale if preset else 15)
        ),
        allow_discounts=bool(ov.get("allow_discounts", preset.allow_discounts if preset else False)),
        max_active_services=int(ov.get("max_active_services", preset.max_active_services if preset else 0)),
        daily_gb_cap=int(ov.get("daily_gb_cap", preset.daily_gb_cap if preset else 0)),
        watermark_text=str(ov.get("watermark_text", preset.watermark_text if preset else "")),
        preset_id=preset.id if preset else None,
        verify_token=verify_token,
    )

    if on_step is not None:
        await on_step("token", "done")
        await on_step("shop", "done")

    apply_report = {"bound_panels": 0, "paused_plans": 0, "cloned_plans": 0}
    if on_step is not None:
        await on_step("panels", "running")
    if preset is not None:
        apply_report = await apply_preset_to_partner(
            session,
            preset=preset,
            shop=shop,
            cfg=cfg,
            provision_panels=True,
            clone_plans=preset.clone_starter_plans,
        )
    elif ov.get("panels"):
        for spec in ov["panels"]:
            pid = int(spec.get("parent_panel_id") or 0)
            parent_panel = await session.get(Panel, pid)
            if parent_panel and parent_panel.shop_id == parent_shop.id:
                try:
                    await pb.bind_panel_to_partner(
                        session,
                        partner_shop=shop,
                        parent_panel=parent_panel,
                        role_id=spec.get("role_id"),
                        allowed_group_ids=list(spec.get("allowed_group_ids") or []),
                        min_price_per_gb_override=spec.get("min_price_per_gb_override"),
                        min_price_per_day_override=spec.get("min_price_per_day_override"),
                        data_limit_bytes=int(spec.get("data_limit_bytes") or 0),
                        max_users=spec.get("max_users"),
                        auto_provision=bool(spec.get("auto_provision", True)),
                    )
                    apply_report["bound_panels"] += 1
                except pb.PartnerBotError:
                    pass

    app.status = "completed"
    app.created_shop_id = shop.id
    app.completed_at = utcnow()
    await session.flush()
    if on_step is not None:
        await on_step("panels", "done")
        await on_step("plans", "done")
    return shop, cfg, apply_report


# ============================================================================
# 7. PANEL QUOTA 80% MONITOR & ONE-CLICK BUMP
# ============================================================================


async def check_panel_quota_warnings(session: AsyncSession, parent_shop_id: int) -> list[dict[str, Any]]:
    """Detect partner panel bindings approaching >= warn_pct (default 80%) of user/GB quota."""
    configs = list(
        await session.scalars(
            select(PartnerBotConfig).where(PartnerBotConfig.parent_shop_id == parent_shop_id)
        )
    )
    alerts: list[dict[str, Any]] = []
    for cfg in configs:
        warn_pct = max(50, min(99, int(cfg.panel_quota_warn_pct or 80)))
        bindings = await pb.list_bindings(session, cfg.shop_id, active_only=True)
        for b in bindings:
            if not b.child_panel_id:
                continue
            active_users = int(
                await session.scalar(
                    select(func.count(Service.id)).where(
                        Service.shop_id == cfg.shop_id,
                        Service.panel_id == b.child_panel_id,
                        Service.status.in_((ServiceStatus.ACTIVE, ServiceStatus.ON_HOLD)),
                    )
                )
                or 0
            )
            sold_gb = int(
                await session.scalar(
                    select(func.coalesce(func.sum(PartnerOrderLedger.data_gb), 0)).where(
                        PartnerOrderLedger.shop_id == cfg.shop_id,
                        PartnerOrderLedger.panel_id == b.child_panel_id,
                        PartnerOrderLedger.status == "earned",
                    )
                )
                or 0
            )
            user_pct = (
                round((active_users / b.max_users) * 100, 1) if b.max_users and b.max_users > 0 else 0.0
            )
            gb_limit = b.data_limit_bytes / (1024**3) if b.data_limit_bytes > 0 else 0.0
            gb_pct = round((sold_gb / gb_limit) * 100, 1) if gb_limit > 0 else 0.0
            if user_pct >= warn_pct or gb_pct >= warn_pct:
                alerts.append(
                    {
                        "shop_id": cfg.shop_id,
                        "binding_id": b.id,
                        "parent_panel_id": b.parent_panel_id,
                        "active_users": active_users,
                        "max_users": b.max_users,
                        "user_pct": user_pct,
                        "sold_gb": sold_gb,
                        "gb_limit": round(gb_limit, 1),
                        "gb_pct": gb_pct,
                    }
                )
    return alerts


async def adjust_binding_quota(
    session: AsyncSession,
    binding: PartnerPanelBinding,
    *,
    data_limit_bytes: int | None = None,
    max_users: int | None = None,
) -> PartnerPanelBinding:
    if data_limit_bytes is not None:
        binding.data_limit_bytes = max(0, int(data_limit_bytes))
    if max_users is not None:
        binding.max_users = max(1, int(max_users)) if max_users > 0 else None
    await session.flush()
    return binding


# ============================================================================
# 8. SAFE OFFBOARDING (HOLD/STOP BOT + MIGRATE SERVICES/CUSTOMERS)
# ============================================================================


async def offboard_partner_bot(
    session: AsyncSession,
    *,
    parent_shop_id: int,
    shop_id: int,
    target_shop_id: int | None = None,
    disable_panel_admins: bool = True,
) -> dict[str, Any]:
    """Safely offboard a partner bot without breaking active VPN users.

    1. Puts sales on hold and disables the partner bot.
    2. Migrates all active/on-hold Services (and maps Customers by telegram_id) to
       `target_shop_id` (defaulting to `parent_shop_id`).
    3. Disables auto-created panel bindings (keeping VPN users intact on parent panels).
    """
    shop = await session.get(Shop, shop_id)
    if shop is None or shop.parent_id != parent_shop_id:
        raise NetworkError("child_shop_not_found")
    dest_shop_id = target_shop_id or parent_shop_id
    dest_shop = await session.get(Shop, dest_shop_id)
    if dest_shop is None or (dest_shop.id != parent_shop_id and dest_shop.parent_id != parent_shop_id):
        raise NetworkError("invalid_target_shop")
    if dest_shop.id == shop.id:
        raise NetworkError("invalid_target_shop")

    cfg = await pb.get_config(session, shop.id)
    if cfg is not None:
        cfg.hold_sales = True
    shop.status = ShopStatus.SUSPENDED
    await shop_settings.set_many(session, shop.id, {"bot_enabled": False})

    # Map child_panel_id -> parent_panel_id so migrated services point to parent panels cleanly.
    bindings = await pb.list_bindings(session, shop.id, active_only=False)
    panel_remap = {b.child_panel_id: b.parent_panel_id for b in bindings if b.child_panel_id}

    services = list(
        await session.scalars(
            select(Service).where(
                Service.shop_id == shop.id,
                Service.status.in_((ServiceStatus.ACTIVE, ServiceStatus.ON_HOLD)),
            )
        )
    )
    migrated_customers = 0
    migrated_services = 0
    customer_map: dict[int, int] = {}

    for svc in services:
        old_cust = await session.get(Customer, svc.customer_id)
        if old_cust is not None:
            if old_cust.id not in customer_map:
                dest_cust = await session.scalar(
                    select(Customer).where(
                        Customer.shop_id == dest_shop.id,
                        Customer.telegram_id == old_cust.telegram_id,
                    )
                )
                if dest_cust is None:
                    dest_cust = Customer(
                        shop_id=dest_shop.id,
                        telegram_id=old_cust.telegram_id,
                        username=old_cust.username,
                        first_name=old_cust.first_name,
                        locale=old_cust.locale,
                    )
                    session.add(dest_cust)
                    await session.flush()
                    migrated_customers += 1
                customer_map[old_cust.id] = dest_cust.id
            svc.set_volume_muted(False)
            svc.customer_id = customer_map[old_cust.id]
        svc.shop_id = dest_shop.id
        if svc.panel_id in panel_remap and dest_shop.id == parent_shop_id:
            svc.panel_id = panel_remap[svc.panel_id]
        migrated_services += 1

    disabled_bindings = 0
    if disable_panel_admins:
        for b in bindings:
            if b.is_active:
                await pb.disable_panel_binding(session, b)
                disabled_bindings += 1

    await session.flush()
    return {
        "shop_id": shop.id,
        "target_shop_id": dest_shop.id,
        "migrated_services": migrated_services,
        "migrated_customers": migrated_customers,
        "disabled_bindings": disabled_bindings,
    }


# ============================================================================
# 9. LEADERBOARD, RISK RADAR & NIGHTLY DIGEST
# ============================================================================


async def partner_network_leaderboard(session: AsyncSession, parent_shop_id: int) -> dict[str, Any]:
    """Comprehensive network health, ranking, unpaid liability, and risk radar."""
    now = utcnow()
    cut_30d = now - timedelta(days=30)
    cut_7d = now - timedelta(days=7)
    cut_14d = now - timedelta(days=14)

    configs = list(
        await session.scalars(
            select(PartnerBotConfig).where(PartnerBotConfig.parent_shop_id == parent_shop_id)
        )
    )
    quota_alerts = await check_panel_quota_warnings(session, parent_shop_id)
    quota_by_shop: dict[int, list[dict[str, Any]]] = {}
    for qa in quota_alerts:
        quota_by_shop.setdefault(qa["shop_id"], []).append(qa)

    rows: list[dict[str, Any]] = []
    total_gross_30d = 0
    total_unpaid_available = 0
    total_unpaid_pending = 0
    total_net_parent_30d = 0

    for cfg in configs:
        shop = await session.get(Shop, cfg.shop_id)
        if shop is None:
            continue
        summary = await pb.financial_summary(session, shop.id)
        s30 = (
            await session.execute(
                select(
                    func.count(PartnerOrderLedger.id),
                    func.coalesce(func.sum(PartnerOrderLedger.sale_amount), 0),
                    func.coalesce(func.sum(PartnerOrderLedger.partner_share), 0),
                ).where(
                    PartnerOrderLedger.shop_id == shop.id,
                    PartnerOrderLedger.status == "earned",
                    PartnerOrderLedger.created_at >= cut_30d,
                )
            )
        ).one()
        orders_30d = int(s30[0] or 0)
        gross_30d = int(s30[1] or 0)
        share_30d = int(s30[2] or 0)
        net_parent_30d = max(0, gross_30d - share_30d)

        # Week-over-week drop detection
        sales_this_wk = int(
            await session.scalar(
                select(func.coalesce(func.sum(PartnerOrderLedger.sale_amount), 0)).where(
                    PartnerOrderLedger.shop_id == shop.id,
                    PartnerOrderLedger.status == "earned",
                    PartnerOrderLedger.created_at >= cut_7d,
                )
            )
            or 0
        )
        sales_prev_wk = int(
            await session.scalar(
                select(func.coalesce(func.sum(PartnerOrderLedger.sale_amount), 0)).where(
                    PartnerOrderLedger.shop_id == shop.id,
                    PartnerOrderLedger.status == "earned",
                    PartnerOrderLedger.created_at >= cut_14d,
                    PartnerOrderLedger.created_at < cut_7d,
                )
            )
            or 0
        )
        reversed_30d = int(
            await session.scalar(
                select(func.count(PartnerOrderLedger.id)).where(
                    PartnerOrderLedger.shop_id == shop.id,
                    PartnerOrderLedger.status == "reversed",
                    PartnerOrderLedger.created_at >= cut_30d,
                )
            )
            or 0
        )
        trials_30d = int(
            await session.scalar(
                select(func.count(TrialGrant.id)).where(
                    TrialGrant.shop_id == shop.id,
                    TrialGrant.created_at >= cut_30d,
                )
            )
            or 0
        )
        open_tickets = int(
            await session.scalar(
                select(func.count(Ticket.id)).where(
                    Ticket.shop_id == shop.id,
                    Ticket.status != TicketStatus.CLOSED,
                )
            )
            or 0
        )
        active_services = int(
            await session.scalar(
                select(func.count(Service.id)).where(
                    Service.shop_id == shop.id,
                    Service.status == ServiceStatus.ACTIVE,
                )
            )
            or 0
        )

        risks: list[str] = []
        if sales_prev_wk >= 500_000 and sales_this_wk < int(sales_prev_wk * 0.6):
            risks.append("sales_drop")
        refund_rate = round((reversed_30d / max(1, orders_30d + reversed_30d)) * 100, 1)
        if reversed_30d >= 3 and refund_rate >= 10.0:
            risks.append("high_refunds")
        trial_abuse, trial_ratio = evaluate_trial_ratio(
            trials_count=trials_30d,
            paid_orders_count=orders_30d,
            min_trials=cfg.trial_ratio_min_trials,
            max_trials_per_sale=cfg.trial_ratio_max_per_sale,
        )
        if trial_abuse or cfg.trial_auto_paused:
            risks.append("trial_abuse")
        if open_tickets >= 5:
            risks.append("high_tickets")
        if shop.id in quota_by_shop:
            risks.append("panel_quota_80")

        total_gross_30d += gross_30d
        total_net_parent_30d += net_parent_30d
        total_unpaid_available += int(summary["remaining_payable"])
        total_unpaid_pending += int(summary["pending_share"])

        rows.append(
            {
                "shop_id": shop.id,
                "title": shop.title,
                "bot_username": shop.bot_username,
                "hold_sales": cfg.hold_sales,
                "orders_30d": orders_30d,
                "gross_30d": gross_30d,
                "partner_share_30d": share_30d,
                "net_parent_30d": net_parent_30d,
                "active_services": active_services,
                "remaining_payable": int(summary["remaining_payable"]),
                "pending_share": int(summary["pending_share"]),
                "refund_rate": refund_rate,
                "trials_30d": trials_30d,
                "trial_ratio": trial_ratio,
                "open_tickets": open_tickets,
                "risks": risks,
                "quota_alerts": quota_by_shop.get(shop.id, []),
            }
        )

    rows.sort(key=lambda r: (r["gross_30d"], r["orders_30d"]), reverse=True)
    pending_apps = int(
        await session.scalar(
            select(func.count(PartnerApplication.id)).where(
                PartnerApplication.parent_shop_id == parent_shop_id,
                PartnerApplication.status == "pending",
            )
        )
        or 0
    )
    pending_payouts = int(
        await session.scalar(
            select(func.count(PartnerPayoutRequest.id)).where(
                PartnerPayoutRequest.parent_shop_id == parent_shop_id,
                PartnerPayoutRequest.status == "pending",
            )
        )
        or 0
    )
    open_partner_tickets = int(
        await session.scalar(
            select(func.count(PartnerTicket.id)).where(
                PartnerTicket.parent_shop_id == parent_shop_id,
                PartnerTicket.status == "open",
            )
        )
        or 0
    )
    return {
        "totals": {
            "partners_count": len(rows),
            "gross_30d": total_gross_30d,
            "net_parent_30d": total_net_parent_30d,
            "unpaid_available": total_unpaid_available,
            "unpaid_pending": total_unpaid_pending,
            "pending_applications": pending_apps,
            "pending_payout_requests": pending_payouts,
            "open_partner_tickets": open_partner_tickets,
            "risk_count": sum(1 for r in rows if r["risks"]),
        },
        "items": rows,
    }


# ============================================================================
# 10. BROADCAST EXCLUSIVELY TO CHILD-BOT OWNERS
# ============================================================================


async def broadcast_to_partner_owners(
    session: AsyncSession,
    *,
    parent_shop_id: int,
    text: str,
    kind_filter: str = "all",  # all | partner | own | reseller
) -> dict[str, int]:
    """Send a Telegram announcement strictly to the owners of child bots under `parent_shop_id`."""
    from paurubot.db.models import PanelAccount, ResellerProfile
    from paurubot.notifications import telegram

    shops = list(await session.scalars(select(Shop).where(Shop.parent_id == parent_shop_id)))
    owner_telegram_ids: set[int] = set()
    for shop in shops:
        is_partner = pb.is_partner_shop(shop)
        is_own = bool(shop.own_account_id)
        kind = "partner" if is_partner else ("own" if is_own else "reseller")
        if kind_filter != "all" and kind != kind_filter:
            continue
        cust_id: int | None = shop.own_owner_customer_id
        if cust_id is None and shop.own_account_id:
            acc = await session.get(PanelAccount, shop.own_account_id)
            cust_id = acc.customer_id if acc else None
        if cust_id is None and shop.reseller_profile_id:
            prof = await session.get(ResellerProfile, shop.reseller_profile_id)
            cust_id = prof.customer_id if prof else None
        if cust_id:
            cust = await session.get(Customer, cust_id)
            if cust and cust.telegram_id:
                owner_telegram_ids.add(int(cust.telegram_id))

    sent = 0
    failed = 0
    for tg_id in sorted(owner_telegram_ids):
        try:
            ok = await telegram.send_text(tg_id, text, shop_id=parent_shop_id)
            if ok:
                sent += 1
            else:
                failed += 1
        except Exception:
            failed += 1
    return {"targeted": len(owner_telegram_ids), "sent": sent, "failed": failed}


# ============================================================================
# 11. DIRECT PRIORITY PARTNER TICKETS
# ============================================================================


async def open_partner_ticket(
    session: AsyncSession,
    *,
    parent_shop_id: int,
    shop_id: int,
    customer_id: int,
    subject: str,
    body: str,
    priority: str = "high",
    related_order_id: int | None = None,
    related_service_id: int | None = None,
) -> PartnerTicket:
    subj = (subject or "").strip()[:140]
    msg_body = (body or "").strip()[:4000]
    if not subj or not msg_body:
        raise NetworkError("ticket_content_required")
    prio = priority if priority in {"normal", "high", "urgent"} else "high"
    ticket = PartnerTicket(
        parent_shop_id=parent_shop_id,
        shop_id=shop_id,
        customer_id=customer_id,
        subject=subj,
        priority=prio,
        status="open",
        related_order_id=related_order_id,
        related_service_id=related_service_id,
    )
    session.add(ticket)
    await session.flush()
    session.add(
        PartnerTicketMessage(
            ticket_id=ticket.id,
            author_type="partner",
            author_id=customer_id,
            body=msg_body,
        )
    )
    await session.flush()
    return ticket


async def reply_partner_ticket(
    session: AsyncSession,
    ticket: PartnerTicket,
    *,
    author_type: str,  # partner | staff
    author_id: int | None,
    body: str,
) -> PartnerTicketMessage:
    if ticket.status == "closed":
        raise NetworkError("ticket_closed")
    msg_body = (body or "").strip()[:4000]
    if not msg_body:
        raise NetworkError("ticket_content_required")
    msg = PartnerTicketMessage(
        ticket_id=ticket.id,
        author_type=author_type,
        author_id=author_id,
        body=msg_body,
    )
    session.add(msg)
    ticket.status = "answered" if author_type == "staff" else "open"
    await session.flush()
    return msg


async def close_partner_ticket(session: AsyncSession, ticket: PartnerTicket) -> PartnerTicket:
    ticket.status = "closed"
    ticket.closed_at = utcnow()
    await session.flush()
    return ticket
