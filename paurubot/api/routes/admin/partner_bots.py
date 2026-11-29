"""Admin API for Partner Own-Bots (multi-panel auto-admin, parent gateways, floor pricing, manual payouts)."""

from __future__ import annotations

from typing import Annotated, Any, Literal

from fastapi import APIRouter, Depends, HTTPException
from pydantic import BaseModel, Field
from sqlalchemy import select

from paurubot.api.deps import DB, StaffContext, require
from paurubot.audit.log import record
from paurubot.core import install_progress, resale
from paurubot.core import partner_bots as pb
from paurubot.db.models import Customer, Panel, PanelKind, Shop
from paurubot.db.models.partner import PartnerBotConfig, PartnerPanelBinding, PartnerPayout
from paurubot.panels import PanelError, driver_for
from paurubot.payments import engine as payments

router = APIRouter(prefix="/api/admin/partner-bots", tags=["partner-bots"])
Manager = Annotated[StaffContext, Depends(require("resellers.manage"))]


def _require_main_shop(ctx: StaffContext) -> None:
    if ctx.scoped or ctx.is_acting:
        raise HTTPException(status_code=403, detail="forbidden")


class PanelBindingSpec(BaseModel):
    parent_panel_id: int
    role_id: int | None = None
    allowed_group_ids: list[str] = Field(default_factory=list)
    min_price_per_gb_override: int | None = Field(default=None, ge=0)
    min_price_per_day_override: int | None = Field(default=None, ge=0)
    data_limit_bytes: int = Field(default=0, ge=0)
    max_users: int | None = Field(default=None, ge=1)
    auto_provision: bool = True


class CreatePartnerBotBody(BaseModel):
    customer_id: int
    token: str = Field(min_length=20, max_length=128)
    title: str = Field(default="", max_length=96)
    # The browser polls the progress of this id while the request runs.
    install_id: str | None = Field(default=None, max_length=64)
    commission_mode: Literal["percent", "markup"] = "percent"
    commission_percent: int = Field(default=20, ge=0, le=100)
    min_price_per_gb: int = Field(default=0, ge=0)
    min_price_per_day: int = Field(default=0, ge=0)
    allow_unlimited_gb: bool = False
    min_unlimited_gb_price: int = Field(default=0, ge=0)
    allow_unlimited_days: bool = False
    min_unlimited_days_price: int = Field(default=0, ge=0)
    allowed_gateways: list[str] = Field(default_factory=list)
    gateway_overrides: dict[str, dict[str, str]] = Field(default_factory=dict)
    allow_trials: bool = False
    trial_max_gb: int = Field(default=1, ge=1, le=50)
    trial_max_days: int = Field(default=1, ge=1, le=30)
    trial_max_daily: int = Field(default=10, ge=0, le=500)
    allow_discounts: bool = False
    max_active_services: int = Field(default=0, ge=0)
    daily_gb_cap: int = Field(default=0, ge=0)
    preset_id: int | None = None
    renewal_commission_percent: int | None = Field(default=None, ge=0, le=100)
    commission_tiers: list[dict[str, Any]] = Field(default_factory=list)
    settlement_hold_days: int = Field(default=3, ge=0, le=60)
    min_payout_amount: int = Field(default=100_000, ge=0)
    trial_ratio_min_trials: int = Field(default=20, ge=0, le=1000)
    trial_ratio_max_per_sale: int = Field(default=15, ge=0, le=500)
    watermark_text: str = Field(default="", max_length=200)
    panel_quota_warn_pct: int = Field(default=80, ge=50, le=99)
    clone_starter_plans: bool = False
    starter_plan_markup_pct: int = Field(default=20, ge=0, le=500)
    panels: list[PanelBindingSpec] = Field(default_factory=list)


class UpdatePartnerBotBody(BaseModel):
    commission_mode: Literal["percent", "markup"] | None = None
    commission_percent: int | None = Field(default=None, ge=0, le=100)
    min_price_per_gb: int | None = Field(default=None, ge=0)
    min_price_per_day: int | None = Field(default=None, ge=0)
    allow_unlimited_gb: bool | None = None
    min_unlimited_gb_price: int | None = Field(default=None, ge=0)
    allow_unlimited_days: bool | None = None
    min_unlimited_days_price: int | None = Field(default=None, ge=0)
    allowed_gateways: list[str] | None = None
    gateway_overrides: dict[str, dict[str, str]] | None = None
    allow_trials: bool | None = None
    trial_max_gb: int | None = Field(default=None, ge=1, le=50)
    trial_max_days: int | None = Field(default=None, ge=1, le=30)
    trial_max_daily: int | None = Field(default=None, ge=0, le=500)
    allow_discounts: bool | None = None
    max_active_services: int | None = Field(default=None, ge=0)
    daily_gb_cap: int | None = Field(default=None, ge=0)
    renewal_commission_percent: int | None = Field(default=None, ge=0, le=100)
    commission_tiers: list[dict[str, Any]] | None = None
    settlement_hold_days: int | None = Field(default=None, ge=0, le=60)
    min_payout_amount: int | None = Field(default=None, ge=0)
    trial_ratio_min_trials: int | None = Field(default=None, ge=0, le=1000)
    trial_ratio_max_per_sale: int | None = Field(default=None, ge=0, le=500)
    trial_auto_paused: bool | None = None
    watermark_text: str | None = Field(default=None, max_length=200)
    panel_quota_warn_pct: int | None = Field(default=None, ge=50, le=99)
    hold_sales: bool | None = None


class UpdateBindingBody(BaseModel):
    allowed_group_ids: list[str] | None = None
    min_price_per_gb_override: int | None = Field(default=None, ge=0)
    min_price_per_day_override: int | None = Field(default=None, ge=0)
    is_active: bool | None = None


class PayoutBody(BaseModel):
    amount: int = Field(gt=0)
    reference: str = Field(default="", max_length=128)
    note: str = Field(default="", max_length=1000)


def _serialize_cfg(cfg: PartnerBotConfig) -> dict[str, Any]:
    return {
        "shop_id": cfg.shop_id,
        "customer_id": cfg.customer_id,
        "commission_mode": cfg.commission_mode,
        "commission_percent": int(cfg.commission_percent),
        "min_price_per_gb": int(cfg.min_price_per_gb),
        "min_price_per_day": int(cfg.min_price_per_day),
        "allow_unlimited_gb": bool(cfg.allow_unlimited_gb),
        "min_unlimited_gb_price": int(cfg.min_unlimited_gb_price),
        "allow_unlimited_days": bool(cfg.allow_unlimited_days),
        "min_unlimited_days_price": int(cfg.min_unlimited_days_price),
        "allowed_gateways": list(cfg.allowed_gateways or []),
        "gateway_overrides": {
            gateway: dict(values or {}) for gateway, values in (cfg.gateway_overrides or {}).items()
        },
        "allow_trials": bool(cfg.allow_trials),
        "trial_max_gb": int(cfg.trial_max_gb),
        "trial_max_days": int(cfg.trial_max_days),
        "trial_max_daily": int(cfg.trial_max_daily),
        "allow_discounts": bool(cfg.allow_discounts),
        "max_active_services": int(cfg.max_active_services),
        "daily_gb_cap": int(cfg.daily_gb_cap),
        "preset_id": cfg.preset_id,
        "renewal_commission_percent": cfg.renewal_commission_percent,
        "commission_tiers": list(cfg.commission_tiers or []),
        "settlement_hold_days": int(cfg.settlement_hold_days or 0),
        "min_payout_amount": int(cfg.min_payout_amount or 0),
        "payout_destination": dict(cfg.payout_destination or {}),
        "trial_ratio_min_trials": int(cfg.trial_ratio_min_trials or 0),
        "trial_ratio_max_per_sale": int(cfg.trial_ratio_max_per_sale or 0),
        "trial_auto_paused": bool(cfg.trial_auto_paused),
        "watermark_text": cfg.watermark_text or "",
        "panel_quota_warn_pct": int(cfg.panel_quota_warn_pct or 80),
        "hold_sales": bool(cfg.hold_sales),
    }


def _serialize_binding(b: PartnerPanelBinding, panel_name: str = "") -> dict[str, Any]:
    return {
        "id": b.id,
        "parent_panel_id": b.parent_panel_id,
        "child_panel_id": b.child_panel_id,
        "panel_name": panel_name,
        "provision_mode": b.provision_mode,
        "panel_admin_username": b.panel_admin_username,
        "role_id": b.role_id,
        "allowed_group_ids": list(b.allowed_group_ids or []),
        "min_price_per_gb_override": b.min_price_per_gb_override,
        "min_price_per_day_override": b.min_price_per_day_override,
        "data_limit_bytes": int(b.data_limit_bytes or 0),
        "max_users": b.max_users,
        "is_active": bool(b.is_active),
    }


@router.get("/parent-options")
async def parent_options(ctx: Manager, db: DB) -> dict[str, Any]:
    """Return parent shop's panels (with PasarGuard roles & groups/inbounds) and available gateways."""
    _require_main_shop(ctx)
    panels = list(
        await db.scalars(
            select(Panel).where(Panel.shop_id == ctx.shop_id, Panel.is_active.is_(True)).order_by(Panel.id)
        )
    )
    panel_rows: list[dict[str, Any]] = []
    for p in panels:
        groups: list[dict[str, str]] = []
        roles: list[dict[str, Any]] = []
        try:
            driver = await driver_for(p)
            opts = await driver.list_options()
            groups = [{"id": o.id, "title": o.title} for o in opts]
            if p.kind == PanelKind.PASARGUARD and hasattr(driver, "list_roles"):
                raw_roles = await driver.list_roles()
                roles = [
                    {"id": r.get("id"), "name": r.get("name")}
                    for r in (raw_roles or [])
                    if isinstance(r, dict)
                ]
        except PanelError:
            pass
        panel_rows.append(
            {
                "id": p.id,
                "name": p.name,
                "kind": str(p.kind.value if hasattr(p.kind, "value") else p.kind),
                "supports_auto_admin": p.kind in pb.AUTO_ADMIN_KINDS,
                "groups": groups,
                "roles": roles,
            }
        )
    gateways = [
        g for g in await payments.available(db, ctx.shop_id) if g not in pb.FORBIDDEN_PARTNER_GATEWAYS
    ]
    gateway_fields = [
        {
            "gateway": gateway,
            "fields": [
                {"key": key, "secret": key not in {"tron_address", "ton_address"}}
                for key in pb.GATEWAY_CREDENTIALS.get(gateway, ())
            ],
        }
        for gateway in gateways
    ]
    return {"panels": panel_rows, "gateways": gateways, "gateway_fields": gateway_fields}


@router.get("")
async def list_partner_bots(ctx: Manager, db: DB) -> dict[str, Any]:
    _require_main_shop(ctx)
    rows = list(
        await db.scalars(
            select(PartnerBotConfig)
            .where(PartnerBotConfig.parent_shop_id == ctx.shop_id)
            .order_by(PartnerBotConfig.id.desc())
        )
    )
    items: list[dict[str, Any]] = []
    for cfg in rows:
        shop = await db.get(Shop, cfg.shop_id)
        customer = await db.get(Customer, cfg.customer_id)
        bindings = await pb.list_bindings(db, cfg.shop_id)
        summary = await pb.financial_summary(db, cfg.shop_id)
        p_ids = [b.parent_panel_id for b in bindings]
        p_map = (
            {p.id: p.name for p in await db.scalars(select(Panel).where(Panel.id.in_(p_ids)))}
            if p_ids
            else {}
        )
        items.append(
            {
                "shop_id": cfg.shop_id,
                "title": shop.title if shop else "",
                "bot_username": shop.bot_username if shop else None,
                "customer": (
                    {
                        "id": customer.id,
                        "name": customer.first_name or customer.username or str(customer.telegram_id),
                        "username": customer.username,
                    }
                    if customer
                    else None
                ),
                "config": _serialize_cfg(cfg),
                "panels": [_serialize_binding(b, p_map.get(b.parent_panel_id, "")) for b in bindings],
                "summary": summary,
            }
        )
    return {"items": items}


@router.post("")
async def create_partner(body: CreatePartnerBotBody, ctx: Manager, db: DB) -> dict[str, Any]:
    _require_main_shop(ctx)
    parent = await db.get(Shop, ctx.shop_id)
    customer = await db.get(Customer, body.customer_id)
    if parent is None or customer is None or customer.shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="customer_not_found")
    install = body.install_id
    if install:
        await install_progress.start(install, owner=f"shop:{ctx.shop_id}")
    try:
        await install_progress.step(install, "token", "running")
        shop, cfg = await pb.create_partner_bot(
            db,
            parent_shop=parent,
            customer=customer,
            token=body.token,
            title=body.title,
            commission_mode=body.commission_mode,
            commission_percent=body.commission_percent,
            min_price_per_gb=body.min_price_per_gb,
            min_price_per_day=body.min_price_per_day,
            allow_unlimited_gb=body.allow_unlimited_gb,
            min_unlimited_gb_price=body.min_unlimited_gb_price,
            allow_unlimited_days=body.allow_unlimited_days,
            min_unlimited_days_price=body.min_unlimited_days_price,
            allowed_gateways=body.allowed_gateways,
            gateway_overrides=body.gateway_overrides,
            allow_trials=body.allow_trials,
            trial_max_gb=body.trial_max_gb,
            trial_max_days=body.trial_max_days,
            trial_max_daily=body.trial_max_daily,
            allow_discounts=body.allow_discounts,
            max_active_services=body.max_active_services,
            daily_gb_cap=body.daily_gb_cap,
            preset_id=body.preset_id,
            renewal_commission_percent=body.renewal_commission_percent,
            commission_tiers=body.commission_tiers,
            settlement_hold_days=body.settlement_hold_days,
            min_payout_amount=body.min_payout_amount,
            trial_ratio_min_trials=body.trial_ratio_min_trials,
            trial_ratio_max_per_sale=body.trial_ratio_max_per_sale,
            watermark_text=body.watermark_text,
            panel_quota_warn_pct=body.panel_quota_warn_pct,
        )
        await install_progress.step(install, "token")
        await install_progress.step(install, "shop")
        bound: list[dict[str, Any]] = []
        if body.panels:
            await install_progress.step(install, "panels", "running")
        for spec in body.panels:
            panel = await db.get(Panel, spec.parent_panel_id)
            if panel is None or panel.shop_id != ctx.shop_id:
                raise pb.PartnerBotError("panel_not_found")
            binding = await pb.bind_panel_to_partner(
                db,
                partner_shop=shop,
                parent_panel=panel,
                role_id=spec.role_id,
                allowed_group_ids=spec.allowed_group_ids,
                min_price_per_gb_override=spec.min_price_per_gb_override,
                min_price_per_day_override=spec.min_price_per_day_override,
                data_limit_bytes=spec.data_limit_bytes,
                max_users=spec.max_users,
                auto_provision=spec.auto_provision,
            )
            bound.append(_serialize_binding(binding, panel.name))
        await install_progress.step(install, "panels")
        await install_progress.step(install, "plans")
    except pb.PartnerBotError as exc:
        await install_progress.fail(install, exc.key)
        raise HTTPException(status_code=400, detail={"error": exc.key, **exc.detail}) from exc
    except Exception:
        await install_progress.fail(install, "install_failed")
        raise

    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="partner_bot.create",
        entity="shop",
        entity_id=shop.id,
        after={"customer_id": customer.id, "panels": len(bound), "gateways": cfg.allowed_gateways},
    )
    await db.commit()
    from paurubot.core import resale

    await install_progress.step(install, "webhook", "running")
    try:
        await resale.point_webhook(shop.id)
    except Exception:
        pass
    await install_progress.step(install, "webhook")
    await install_progress.finish(install, shop_id=shop.id, bot_username=shop.bot_username)
    return {
        "shop_id": shop.id,
        "bot_username": shop.bot_username,
        "config": _serialize_cfg(cfg),
        "panels": bound,
    }


@router.get("/installs/{install_id}")
async def install_status(install_id: str, ctx: Manager) -> dict[str, Any]:
    """Live progress of a creation the browser is already waiting for."""
    _require_main_shop(ctx)
    data = await install_progress.get(install_id)
    if data is None or data.get("owner") != f"shop:{ctx.shop_id}":
        raise HTTPException(status_code=404, detail="install_not_found")
    return data


@router.get("/{shop_id}")
async def get_partner(shop_id: int, ctx: Manager, db: DB) -> dict[str, Any]:
    _require_main_shop(ctx)
    cfg = await pb.get_config(db, shop_id)
    if cfg is None or cfg.parent_shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="partner_bot_not_found")
    shop = await db.get(Shop, shop_id)
    bindings = await pb.list_bindings(db, shop_id)
    p_ids = [b.parent_panel_id for b in bindings]
    p_map = (
        {p.id: p.name for p in await db.scalars(select(Panel).where(Panel.id.in_(p_ids)))} if p_ids else {}
    )
    payouts = list(
        await db.scalars(
            select(PartnerPayout)
            .where(PartnerPayout.shop_id == shop_id)
            .order_by(PartnerPayout.paid_at.desc())
            .limit(50)
        )
    )
    return {
        "shop_id": shop_id,
        "title": shop.title if shop else "",
        "bot_username": shop.bot_username if shop else None,
        "config": _serialize_cfg(cfg),
        "panels": [_serialize_binding(b, p_map.get(b.parent_panel_id, "")) for b in bindings],
        "summary": await pb.financial_summary(db, shop_id),
        "payouts": [
            {
                "id": p.id,
                "amount": int(p.amount),
                "reference": p.reference,
                "note": p.note,
                "paid_at": p.paid_at.isoformat(),
            }
            for p in payouts
        ],
    }


def _partner_or_404(cfg: PartnerBotConfig | None, shop_id: int, parent_shop_id: int) -> None:
    if cfg is None or cfg.parent_shop_id != parent_shop_id:
        raise HTTPException(status_code=404, detail="partner_bot_not_found")


@router.get("/{shop_id}/webhook")
async def partner_webhook(shop_id: int, ctx: Manager, db: DB) -> dict[str, Any]:
    _require_main_shop(ctx)
    _partner_or_404(await pb.get_config(db, shop_id), shop_id, ctx.shop_id)
    return await resale.webhook_status(shop_id)


@router.post("/{shop_id}/webhook/repoint")
async def repoint_partner_webhook(shop_id: int, ctx: Manager, db: DB) -> dict[str, Any]:
    _require_main_shop(ctx)
    _partner_or_404(await pb.get_config(db, shop_id), shop_id, ctx.shop_id)
    await resale.point_webhook(shop_id)
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="partner_bot.webhook_repoint",
        entity="shop",
        entity_id=shop_id,
        after={},
    )
    await db.commit()
    return await resale.webhook_status(shop_id)


@router.patch("/{shop_id}")
async def update_partner(shop_id: int, body: UpdatePartnerBotBody, ctx: Manager, db: DB) -> dict[str, Any]:
    _require_main_shop(ctx)
    cfg = await pb.get_config(db, shop_id)
    if cfg is None or cfg.parent_shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="partner_bot_not_found")

    updates = body.model_dump(exclude_none=True)
    if "allowed_gateways" in updates:
        updates["allowed_gateways"] = pb.sanitize_allowed_gateways(updates["allowed_gateways"])
    if "gateway_overrides" in updates:
        allowed = updates.get("allowed_gateways", cfg.allowed_gateways)
        updates["gateway_overrides"] = pb.sanitize_gateway_overrides(allowed, updates["gateway_overrides"])
    for key, val in updates.items():
        setattr(cfg, key, val)
    await db.flush()

    paused_plans = await pb.enforce_floor_on_plans(db, shop_id, cfg)
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="partner_bot.update",
        entity="shop",
        entity_id=shop_id,
        after={"keys": sorted(updates.keys()), "paused_plans": paused_plans},
    )
    return {"config": _serialize_cfg(cfg), "paused_plans": paused_plans}


@router.post("/{shop_id}/panels")
async def add_partner_panel(shop_id: int, body: PanelBindingSpec, ctx: Manager, db: DB) -> dict[str, Any]:
    _require_main_shop(ctx)
    cfg = await pb.get_config(db, shop_id)
    shop = await db.get(Shop, shop_id)
    panel = await db.get(Panel, body.parent_panel_id)
    if cfg is None or shop is None or cfg.parent_shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="partner_bot_not_found")
    if panel is None or panel.shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="panel_not_found")
    try:
        binding = await pb.bind_panel_to_partner(
            db,
            partner_shop=shop,
            parent_panel=panel,
            role_id=body.role_id,
            allowed_group_ids=body.allowed_group_ids,
            min_price_per_gb_override=body.min_price_per_gb_override,
            min_price_per_day_override=body.min_price_per_day_override,
            data_limit_bytes=body.data_limit_bytes,
            max_users=body.max_users,
            auto_provision=body.auto_provision,
        )
    except pb.PartnerBotError as exc:
        raise HTTPException(status_code=400, detail={"error": exc.key, **exc.detail}) from exc
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="partner_bot.bind_panel",
        entity="shop",
        entity_id=shop_id,
        after={"parent_panel_id": panel.id, "provision_mode": binding.provision_mode},
    )
    return {"binding": _serialize_binding(binding, panel.name)}


@router.patch("/{shop_id}/panels/{binding_id}")
async def update_partner_panel(
    shop_id: int, binding_id: int, body: UpdateBindingBody, ctx: Manager, db: DB
) -> dict[str, Any]:
    _require_main_shop(ctx)
    cfg = await pb.get_config(db, shop_id)
    if cfg is None or cfg.parent_shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="partner_bot_not_found")
    binding = await db.get(PartnerPanelBinding, binding_id)
    if binding is None or binding.shop_id != shop_id:
        raise HTTPException(status_code=404, detail="binding_not_found")
    if body.allowed_group_ids is not None:
        binding.allowed_group_ids = [str(g).strip() for g in body.allowed_group_ids if str(g).strip()]
        if binding.child_panel_id:
            child = await db.get(Panel, binding.child_panel_id)
            if child is not None:
                opts = dict(child.options or {})
                opts["allowed_group_ids"] = list(binding.allowed_group_ids)
                child.options = opts
    if body.min_price_per_gb_override is not None:
        binding.min_price_per_gb_override = body.min_price_per_gb_override
    if body.min_price_per_day_override is not None:
        binding.min_price_per_day_override = body.min_price_per_day_override
    if body.is_active is not None:
        binding.is_active = body.is_active
    await db.flush()
    paused = await pb.enforce_floor_on_plans(db, shop_id, cfg)
    return {"binding": _serialize_binding(binding), "paused_plans": paused}


@router.delete("/{shop_id}/panels/{binding_id}")
async def remove_partner_panel(shop_id: int, binding_id: int, ctx: Manager, db: DB) -> dict[str, Any]:
    _require_main_shop(ctx)
    cfg = await pb.get_config(db, shop_id)
    if cfg is None or cfg.parent_shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="partner_bot_not_found")
    binding = await db.get(PartnerPanelBinding, binding_id)
    if binding is None or binding.shop_id != shop_id:
        raise HTTPException(status_code=404, detail="binding_not_found")
    await pb.disable_panel_binding(db, binding)
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="partner_bot.disable_panel",
        entity="shop",
        entity_id=shop_id,
        after={"binding_id": binding_id, "parent_panel_id": binding.parent_panel_id},
    )
    return {"ok": True}


@router.post("/{shop_id}/payouts")
async def create_payout(shop_id: int, body: PayoutBody, ctx: Manager, db: DB) -> dict[str, Any]:
    _require_main_shop(ctx)
    cfg = await pb.get_config(db, shop_id)
    if cfg is None or cfg.parent_shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="partner_bot_not_found")
    try:
        payout = await pb.record_manual_payout(
            db,
            parent_shop_id=ctx.shop_id,
            shop_id=shop_id,
            amount=body.amount,
            reference=body.reference,
            note=body.note,
            staff_id=ctx.staff.id,
        )
    except pb.PartnerBotError as exc:
        raise HTTPException(status_code=400, detail=exc.key) from exc
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="partner_bot.payout",
        entity="shop",
        entity_id=shop_id,
        after={"amount": body.amount, "reference": body.reference},
    )
    return {
        "payout": {
            "id": payout.id,
            "amount": int(payout.amount),
            "reference": payout.reference,
            "note": payout.note,
            "paid_at": payout.paid_at.isoformat(),
        },
        "summary": await pb.financial_summary(db, shop_id),
    }


# ============================================================================
# PARTNER NETWORK HUB ROUTES (Presets, Clone Plans, Payout Requests,
# Approval-First Applications, Offboarding, Quota, Leaderboard, Broadcast, Tickets)
# ============================================================================


class PresetBody(BaseModel):
    name: str = Field(min_length=1, max_length=64)
    description: str = Field(default="", max_length=500)
    commission_mode: Literal["percent", "markup"] = "percent"
    commission_percent: int = Field(default=20, ge=0, le=100)
    renewal_commission_percent: int | None = Field(default=None, ge=0, le=100)
    commission_tiers: list[dict[str, Any]] = Field(default_factory=list)
    settlement_hold_days: int = Field(default=3, ge=0, le=60)
    min_payout_amount: int = Field(default=100_000, ge=0)
    min_price_per_gb: int = Field(default=0, ge=0)
    min_price_per_day: int = Field(default=0, ge=0)
    allow_unlimited_gb: bool = False
    min_unlimited_gb_price: int = Field(default=0, ge=0)
    allow_unlimited_days: bool = False
    min_unlimited_days_price: int = Field(default=0, ge=0)
    allowed_gateways: list[str] = Field(default_factory=list)
    allow_trials: bool = False
    trial_max_gb: int = Field(default=1, ge=1, le=50)
    trial_max_days: int = Field(default=1, ge=1, le=30)
    trial_max_daily: int = Field(default=10, ge=0, le=500)
    trial_ratio_min_trials: int = Field(default=20, ge=0, le=1000)
    trial_ratio_max_per_sale: int = Field(default=15, ge=0, le=500)
    allow_discounts: bool = False
    max_active_services: int = Field(default=0, ge=0)
    daily_gb_cap: int = Field(default=0, ge=0)
    watermark_text: str = Field(default="", max_length=200)
    panels: list[dict[str, Any]] = Field(default_factory=list)
    feature_overrides: dict[str, bool] = Field(default_factory=dict)
    clone_starter_plans: bool = True
    starter_plan_markup_pct: int = Field(default=20, ge=0, le=500)


class ClonePlansBody(BaseModel):
    markup_pct: int = Field(default=20, ge=0, le=500)
    limit: int = Field(default=25, ge=1, le=50)


class QuotaBumpBody(BaseModel):
    data_limit_bytes: int | None = Field(default=None, ge=0)
    max_users: int | None = Field(default=None, ge=0)


class OffboardBody(BaseModel):
    target_shop_id: int | None = Field(default=None, gt=0)
    disable_panel_admins: bool = True


class ApprovePayoutReqBody(BaseModel):
    reference: str = Field(default="", max_length=128)
    admin_note: str = Field(default="", max_length=1000)
    credit_to_parent_wallet: bool = False


class RejectNoteBody(BaseModel):
    admin_note: str = Field(default="", max_length=1000)


class ApproveApplicationBody(BaseModel):
    preset_id: int | None = Field(default=None, gt=0)
    approved_config: dict[str, Any] = Field(default_factory=dict)
    admin_note: str = Field(default="", max_length=1000)


class OwnerBroadcastBody(BaseModel):
    text: str = Field(min_length=1, max_length=3500)
    kind_filter: Literal["all", "partner", "own", "reseller"] = "all"


class TicketReplyBody(BaseModel):
    body: str = Field(min_length=1, max_length=4000)


@router.get("/network/leaderboard")
async def network_leaderboard(ctx: Manager, db: DB) -> dict[str, Any]:
    from paurubot.core import partner_network as pn

    _require_main_shop(ctx)
    return await pn.partner_network_leaderboard(db, ctx.shop_id)


@router.get("/network/presets")
async def list_presets(ctx: Manager, db: DB) -> dict[str, Any]:
    from paurubot.core import partner_network as pn
    from paurubot.db.models.partner import PartnerPreset

    _require_main_shop(ctx)
    rows = list(
        await db.scalars(
            select(PartnerPreset)
            .where(PartnerPreset.parent_shop_id == ctx.shop_id)
            .order_by(PartnerPreset.id.desc())
        )
    )
    return {"items": [pn.serialize_preset(r) for r in rows]}


@router.post("/network/presets", status_code=201)
async def create_preset(body: PresetBody, ctx: Manager, db: DB) -> dict[str, Any]:
    from paurubot.core import partner_network as pn
    from paurubot.db.models.partner import PartnerPreset

    _require_main_shop(ctx)
    row = PartnerPreset(
        parent_shop_id=ctx.shop_id,
        name=body.name.strip()[:64],
        description=body.description.strip()[:500],
        commission_mode=body.commission_mode,
        commission_percent=body.commission_percent,
        renewal_commission_percent=body.renewal_commission_percent,
        commission_tiers=pb.sanitize_commission_tiers(body.commission_tiers),
        settlement_hold_days=body.settlement_hold_days,
        min_payout_amount=body.min_payout_amount,
        min_price_per_gb=body.min_price_per_gb,
        min_price_per_day=body.min_price_per_day,
        allow_unlimited_gb=body.allow_unlimited_gb,
        min_unlimited_gb_price=body.min_unlimited_gb_price,
        allow_unlimited_days=body.allow_unlimited_days,
        min_unlimited_days_price=body.min_unlimited_days_price,
        allowed_gateways=pb.sanitize_allowed_gateways(body.allowed_gateways),
        allow_trials=body.allow_trials,
        trial_max_gb=body.trial_max_gb,
        trial_max_days=body.trial_max_days,
        trial_max_daily=body.trial_max_daily,
        trial_ratio_min_trials=body.trial_ratio_min_trials,
        trial_ratio_max_per_sale=body.trial_ratio_max_per_sale,
        allow_discounts=body.allow_discounts,
        max_active_services=body.max_active_services,
        daily_gb_cap=body.daily_gb_cap,
        watermark_text=body.watermark_text.strip()[:200],
        panels=list(body.panels or []),
        feature_overrides=dict(body.feature_overrides or {}),
        clone_starter_plans=body.clone_starter_plans,
        starter_plan_markup_pct=body.starter_plan_markup_pct,
    )
    db.add(row)
    await db.flush()
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="partner_preset.create",
        entity="partner_preset",
        entity_id=row.id,
        after={"name": row.name},
    )
    return {"preset": pn.serialize_preset(row)}


@router.put("/network/presets/{preset_id}")
async def update_preset(preset_id: int, body: PresetBody, ctx: Manager, db: DB) -> dict[str, Any]:
    from paurubot.core import partner_network as pn
    from paurubot.db.models.partner import PartnerPreset

    _require_main_shop(ctx)
    row = await db.get(PartnerPreset, preset_id)
    if row is None or row.parent_shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="preset_not_found")
    data = body.model_dump()
    data["allowed_gateways"] = pb.sanitize_allowed_gateways(data["allowed_gateways"])
    data["commission_tiers"] = pb.sanitize_commission_tiers(data["commission_tiers"])
    for k, v in data.items():
        setattr(row, k, v)
    await db.flush()
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="partner_preset.update",
        entity="partner_preset",
        entity_id=row.id,
        after={"name": row.name},
    )
    return {"preset": pn.serialize_preset(row)}


@router.delete("/network/presets/{preset_id}")
async def delete_preset(preset_id: int, ctx: Manager, db: DB) -> dict[str, bool]:
    from paurubot.db.models.partner import PartnerPreset

    _require_main_shop(ctx)
    row = await db.get(PartnerPreset, preset_id)
    if row is None or row.parent_shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="preset_not_found")
    await db.delete(row)
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="partner_preset.delete",
        entity="partner_preset",
        entity_id=preset_id,
    )
    return {"deleted": True}


@router.post("/{shop_id}/apply-preset/{preset_id}")
async def apply_preset(shop_id: int, preset_id: int, ctx: Manager, db: DB) -> dict[str, Any]:
    from paurubot.core import partner_network as pn
    from paurubot.db.models.partner import PartnerPreset

    _require_main_shop(ctx)
    cfg = await pb.get_config(db, shop_id)
    shop = await db.get(Shop, shop_id)
    preset = await db.get(PartnerPreset, preset_id)
    if cfg is None or shop is None or cfg.parent_shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="partner_bot_not_found")
    if preset is None or preset.parent_shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="preset_not_found")
    result = await pn.apply_preset_to_partner(db, preset=preset, shop=shop, cfg=cfg)
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="partner_bot.apply_preset",
        entity="shop",
        entity_id=shop.id,
        after={"preset_id": preset.id, **result},
    )
    return {"ok": True, **result, "config": _serialize_cfg(cfg)}


@router.post("/{shop_id}/clone-plans")
async def clone_plans(shop_id: int, body: ClonePlansBody, ctx: Manager, db: DB) -> dict[str, Any]:
    from paurubot.core import partner_network as pn

    _require_main_shop(ctx)
    cfg = await pb.get_config(db, shop_id)
    if cfg is None or cfg.parent_shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="partner_bot_not_found")
    try:
        plans = await pn.clone_starter_plans(
            db,
            parent_shop_id=ctx.shop_id,
            child_shop_id=shop_id,
            markup_pct=body.markup_pct,
            limit=body.limit,
        )
    except pn.NetworkError as exc:
        raise HTTPException(status_code=422, detail=exc.key) from None
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="partner_bot.clone_plans",
        entity="shop",
        entity_id=shop_id,
        after={"cloned": len(plans), "markup_pct": body.markup_pct},
    )
    return {"cloned": len(plans), "plan_names": [p.title for p in plans]}


@router.post("/{shop_id}/panels/{binding_id}/quota")
async def bump_panel_quota(
    shop_id: int, binding_id: int, body: QuotaBumpBody, ctx: Manager, db: DB
) -> dict[str, Any]:
    from paurubot.core import partner_network as pn

    _require_main_shop(ctx)
    cfg = await pb.get_config(db, shop_id)
    binding = await db.get(PartnerPanelBinding, binding_id)
    if cfg is None or cfg.parent_shop_id != ctx.shop_id or binding is None or binding.shop_id != shop_id:
        raise HTTPException(status_code=404, detail="binding_not_found")
    await pn.adjust_binding_quota(
        db, binding, data_limit_bytes=body.data_limit_bytes, max_users=body.max_users
    )
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="partner_bot.quota_bump",
        entity="partner_panel_binding",
        entity_id=binding.id,
        after={"data_limit_bytes": binding.data_limit_bytes, "max_users": binding.max_users},
    )
    return {
        "id": binding.id,
        "data_limit_bytes": int(binding.data_limit_bytes or 0),
        "max_users": binding.max_users,
    }


@router.post("/{shop_id}/offboard")
async def offboard_bot(shop_id: int, body: OffboardBody, ctx: Manager, db: DB) -> dict[str, Any]:
    from paurubot.core import partner_network as pn

    _require_main_shop(ctx)
    try:
        report = await pn.offboard_partner_bot(
            db,
            parent_shop_id=ctx.shop_id,
            shop_id=shop_id,
            target_shop_id=body.target_shop_id,
            disable_panel_admins=body.disable_panel_admins,
        )
    except pn.NetworkError as exc:
        raise HTTPException(status_code=422, detail=exc.key) from None
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="partner_bot.offboard",
        entity="shop",
        entity_id=shop_id,
        after=report,
    )
    return report


@router.get("/network/payout-requests")
async def list_payout_requests(ctx: Manager, db: DB, status: str | None = None) -> dict[str, Any]:
    from paurubot.db.models.partner import PartnerPayoutRequest

    _require_main_shop(ctx)
    stmt = select(PartnerPayoutRequest).where(PartnerPayoutRequest.parent_shop_id == ctx.shop_id)
    if status:
        stmt = stmt.where(PartnerPayoutRequest.status == status)
    rows = list(await db.scalars(stmt.order_by(PartnerPayoutRequest.id.desc()).limit(100)))
    items = []
    for r in rows:
        shop = await db.get(Shop, r.shop_id)
        cust = await db.get(Customer, r.customer_id)
        items.append(
            {
                "id": r.id,
                "shop_id": r.shop_id,
                "shop_title": shop.title if shop else "",
                "bot_username": shop.bot_username if shop else None,
                "customer_name": cust.staff_label if cust else str(r.customer_id),
                "amount": int(r.amount),
                "method": r.method,
                "destination": r.destination,
                "holder_name": r.holder_name,
                "status": r.status,
                "reference": r.reference,
                "admin_note": r.admin_note,
                "created_at": r.created_at.isoformat(),
                "reviewed_at": r.reviewed_at.isoformat() if r.reviewed_at else None,
            }
        )
    return {"items": items}


@router.post("/network/payout-requests/{req_id}/approve")
async def approve_payout_req(req_id: int, body: ApprovePayoutReqBody, ctx: Manager, db: DB) -> dict[str, Any]:
    from paurubot.core import partner_network as pn
    from paurubot.db.models.partner import PartnerPayoutRequest

    _require_main_shop(ctx)
    req = await db.get(PartnerPayoutRequest, req_id)
    if req is None or req.parent_shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="payout_request_not_found")
    try:
        req, payout = await pn.approve_payout_request(
            db,
            req,
            staff_id=ctx.staff.id,
            reference=body.reference,
            admin_note=body.admin_note,
            credit_to_parent_wallet=body.credit_to_parent_wallet,
        )
    except (pn.NetworkError, pb.PartnerBotError) as exc:
        raise HTTPException(status_code=422, detail=exc.key) from None
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="partner_payout_request.approve",
        entity="partner_payout_request",
        entity_id=req.id,
        after={"amount": int(req.amount), "method": payout.method, "reference": payout.reference},
    )
    return {"id": req.id, "status": req.status, "payout_id": payout.id, "reference": payout.reference}


@router.post("/network/payout-requests/{req_id}/reject")
async def reject_payout_req(req_id: int, body: RejectNoteBody, ctx: Manager, db: DB) -> dict[str, Any]:
    from paurubot.core import partner_network as pn
    from paurubot.db.models.partner import PartnerPayoutRequest

    _require_main_shop(ctx)
    req = await db.get(PartnerPayoutRequest, req_id)
    if req is None or req.parent_shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="payout_request_not_found")
    try:
        await pn.reject_payout_request(db, req, staff_id=ctx.staff.id, admin_note=body.admin_note)
    except pn.NetworkError as exc:
        raise HTTPException(status_code=422, detail=exc.key) from None
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="partner_payout_request.reject",
        entity="partner_payout_request",
        entity_id=req.id,
        after={"admin_note": body.admin_note},
    )
    return {"id": req.id, "status": req.status}


@router.get("/network/applications")
async def list_partner_applications(ctx: Manager, db: DB, status: str | None = None) -> dict[str, Any]:
    from paurubot.db.models.partner import PartnerApplication

    _require_main_shop(ctx)
    stmt = select(PartnerApplication).where(PartnerApplication.parent_shop_id == ctx.shop_id)
    if status:
        stmt = stmt.where(PartnerApplication.status == status)
    rows = list(await db.scalars(stmt.order_by(PartnerApplication.id.desc()).limit(100)))
    items = []
    for r in rows:
        cust = await db.get(Customer, r.customer_id)
        items.append(
            {
                "id": r.id,
                "customer_id": r.customer_id,
                "customer_name": cust.staff_label if cust else str(r.customer_id),
                "customer_username": cust.username if cust else None,
                "status": r.status,
                "contact_info": r.contact_info,
                "channel_or_brand": r.channel_or_brand,
                "expected_monthly_sales": r.expected_monthly_sales,
                "note": r.note,
                "preset_id": r.preset_id,
                "created_shop_id": r.created_shop_id,
                "admin_note": r.admin_note,
                "created_at": r.created_at.isoformat(),
                "reviewed_at": r.reviewed_at.isoformat() if r.reviewed_at else None,
                "completed_at": r.completed_at.isoformat() if r.completed_at else None,
            }
        )
    return {"items": items}


@router.post("/network/applications/{app_id}/approve")
async def approve_application(
    app_id: int, body: ApproveApplicationBody, ctx: Manager, db: DB
) -> dict[str, Any]:
    from paurubot.core import partner_network as pn
    from paurubot.db.models.partner import PartnerApplication
    from paurubot.notifications import log_reports, telegram

    _require_main_shop(ctx)
    app = await db.get(PartnerApplication, app_id)
    if app is None or app.parent_shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="application_not_found")
    try:
        await pn.approve_partner_application(
            db,
            app,
            staff_id=ctx.staff.id,
            preset_id=body.preset_id,
            approved_config=body.approved_config,
            admin_note=body.admin_note,
        )
    except pn.NetworkError as exc:
        raise HTTPException(status_code=422, detail=exc.key) from None
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="partner_application.approve",
        entity="partner_application",
        entity_id=app.id,
        after={"preset_id": body.preset_id},
    )
    cust = await db.get(Customer, app.customer_id)
    if cust and cust.telegram_id:
        try:
            texts = await log_reports.shop_texts(db, ctx.shop_id)
            await telegram.send_text(
                int(cust.telegram_id),
                texts("partner_approved_notice"),
                shop_id=ctx.shop_id,
            )
        except Exception:
            pass
    return {"id": app.id, "status": app.status, "preset_id": app.preset_id}


@router.post("/network/applications/{app_id}/reject")
async def reject_application(app_id: int, body: RejectNoteBody, ctx: Manager, db: DB) -> dict[str, Any]:
    from paurubot.core import partner_network as pn
    from paurubot.db.models.partner import PartnerApplication

    _require_main_shop(ctx)
    app = await db.get(PartnerApplication, app_id)
    if app is None or app.parent_shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="application_not_found")
    try:
        await pn.reject_partner_application(db, app, staff_id=ctx.staff.id, admin_note=body.admin_note)
    except pn.NetworkError as exc:
        raise HTTPException(status_code=422, detail=exc.key) from None
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="partner_application.reject",
        entity="partner_application",
        entity_id=app.id,
        after={"admin_note": body.admin_note},
    )
    return {"id": app.id, "status": app.status}


@router.post("/network/broadcast-owners")
async def broadcast_owners(body: OwnerBroadcastBody, ctx: Manager, db: DB) -> dict[str, Any]:
    from paurubot.core import partner_network as pn

    _require_main_shop(ctx)
    res = await pn.broadcast_to_partner_owners(
        db,
        parent_shop_id=ctx.shop_id,
        text=body.text,
        kind_filter=body.kind_filter,
    )
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="partner_network.broadcast_owners",
        entity="shop",
        entity_id=ctx.shop_id,
        after={"kind_filter": body.kind_filter, **res},
    )
    return res


@router.get("/network/tickets")
async def list_partner_tickets(ctx: Manager, db: DB, status: str | None = None) -> dict[str, Any]:
    from paurubot.db.models.partner import PartnerTicket

    _require_main_shop(ctx)
    stmt = select(PartnerTicket).where(PartnerTicket.parent_shop_id == ctx.shop_id)
    if status:
        stmt = stmt.where(PartnerTicket.status == status)
    rows = list(await db.scalars(stmt.order_by(PartnerTicket.updated_at.desc()).limit(100)))
    items = []
    for r in rows:
        shop = await db.get(Shop, r.shop_id)
        cust = await db.get(Customer, r.customer_id)
        items.append(
            {
                "id": r.id,
                "shop_id": r.shop_id,
                "shop_title": shop.title if shop else "",
                "bot_username": shop.bot_username if shop else None,
                "customer_name": cust.staff_label if cust else str(r.customer_id),
                "subject": r.subject,
                "priority": r.priority,
                "status": r.status,
                "related_order_id": r.related_order_id,
                "related_service_id": r.related_service_id,
                "created_at": r.created_at.isoformat(),
                "updated_at": r.updated_at.isoformat(),
            }
        )
    return {"items": items}


@router.get("/network/tickets/{ticket_id}")
async def get_partner_ticket(ticket_id: int, ctx: Manager, db: DB) -> dict[str, Any]:
    from paurubot.db.models.partner import PartnerTicket, PartnerTicketMessage

    _require_main_shop(ctx)
    ticket = await db.get(PartnerTicket, ticket_id)
    if ticket is None or ticket.parent_shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="ticket_not_found")
    msgs = list(
        await db.scalars(
            select(PartnerTicketMessage)
            .where(PartnerTicketMessage.ticket_id == ticket.id)
            .order_by(PartnerTicketMessage.id.asc())
        )
    )
    return {
        "ticket": {
            "id": ticket.id,
            "shop_id": ticket.shop_id,
            "subject": ticket.subject,
            "priority": ticket.priority,
            "status": ticket.status,
            "related_order_id": ticket.related_order_id,
            "related_service_id": ticket.related_service_id,
            "created_at": ticket.created_at.isoformat(),
        },
        "messages": [
            {
                "id": m.id,
                "author_type": m.author_type,
                "body": m.body,
                "created_at": m.created_at.isoformat(),
            }
            for m in msgs
        ],
    }


@router.post("/network/tickets/{ticket_id}/reply")
async def reply_partner_ticket_admin(
    ticket_id: int, body: TicketReplyBody, ctx: Manager, db: DB
) -> dict[str, Any]:
    from paurubot.core import partner_network as pn
    from paurubot.db.models.partner import PartnerTicket

    _require_main_shop(ctx)
    ticket = await db.get(PartnerTicket, ticket_id)
    if ticket is None or ticket.parent_shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="ticket_not_found")
    try:
        msg = await pn.reply_partner_ticket(
            db, ticket, author_type="staff", author_id=ctx.staff.id, body=body.body
        )
    except pn.NetworkError as exc:
        raise HTTPException(status_code=422, detail=exc.key) from None
    return {"id": msg.id, "status": ticket.status, "created_at": msg.created_at.isoformat()}


@router.post("/network/tickets/{ticket_id}/close")
async def close_partner_ticket_admin(ticket_id: int, ctx: Manager, db: DB) -> dict[str, Any]:
    from paurubot.core import partner_network as pn
    from paurubot.db.models.partner import PartnerTicket

    _require_main_shop(ctx)
    ticket = await db.get(PartnerTicket, ticket_id)
    if ticket is None or ticket.parent_shop_id != ctx.shop_id:
        raise HTTPException(status_code=404, detail="ticket_not_found")
    await pn.close_partner_ticket(db, ticket)
    return {"id": ticket.id, "status": ticket.status}
