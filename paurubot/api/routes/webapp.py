"""Mini App API (APP-01). Every handler is scoped to the authenticated customer."""

from __future__ import annotations

import logging
import re
from datetime import datetime
from typing import Annotated, Any, Literal

from fastapi import APIRouter, File, Form, HTTPException, Query, Response, UploadFile
from pydantic import BaseModel, ConfigDict, Field, StrictBool
from sqlalchemy import select

import paurubot.api.routes.webapp_cards as webapp_cards
import paurubot.api.routes.webapp_payment_inbox as webapp_payment_inbox
from paurubot import i18n
from paurubot.api.routes import (
    webapp_auto_renew,
    webapp_discounts,
    webapp_gate,
    webapp_receipts,
    webapp_staff,
    webapp_ticket_media,
    webapp_transfers,
)
from paurubot.api.webapp_auth import WebApp, forced_gate, forget_join_cache
from paurubot.core import (
    account_auto_renew,
    alert_policy,
    brand,
    catalog,
    customer_help,
    customer_preferences,
    customers,
    install_progress,
    marketing,
    order_intents,
    orders,
    panel_accounts,
    pricing,
    renewal_preview,
    reseller_desk,
    tickets,
    trials,
)
from paurubot.core.location_names import display as location_name
from paurubot.db.base import utcnow
from paurubot.db.models import (
    AccountPlan,
    Category,
    Customer,
    DiscountCode,
    ForcedChannel,
    Location,
    Order,
    OrderKind,
    OrderStatus,
    Panel,
    PanelAccount,
    Payment,
    PaymentStatus,
    Plan,
    Service,
    ServiceStatus,
    Ticket,
    TicketDepartment,
    TicketMessage,
    TicketStatus,
)
from paurubot.ledger import wallet
from paurubot.ledger.accounts import wallet_balance
from paurubot.panels import PanelError
from paurubot.payments import engine as payments
from paurubot.payments import order_checkout
from paurubot.payments.base import PaymentError
from paurubot.payments.chains import NETWORKS
from paurubot.provisioning import lifecycle
from paurubot.provisioning.subscription import customer_link
from paurubot.worker import queue

log = logging.getLogger(__name__)
router = APIRouter(prefix="/api/webapp", tags=["webapp"])
router.include_router(webapp_receipts.router)
router.include_router(webapp_cards.router)
router.include_router(webapp_payment_inbox.router)
router.include_router(webapp_transfers.router)
router.include_router(webapp_gate.router)
router.include_router(webapp_discounts.router)
MAX_RECEIPT = 8 * 1024 * 1024


def _iso(value: datetime | None) -> str | None:
    return value.isoformat() if value else None


def service_view(service: Service, cfg: dict[str, Any] | None = None) -> dict[str, Any]:
    from paurubot.panels.registry import delivery_of
    from paurubot.provisioning.subscription import branded_url

    delivery = delivery_of(service.panel.kind if service.panel else None)
    view = _service_base(service, cfg)
    if service.panel is not None and service.panel.national_mode:
        view.update(national_mode=True, subscription_url=None, download_url=None, delivery="stock")
        return view
    view["delivery"] = delivery
    view["sub_formats"] = _sub_formats(service, view.get("subscription_url"), cfg)
    if delivery == "account":
        view["subscription_url"] = None
        view["account"] = {
            "username": service.panel_username,
            "password": (service.panel_data or {}).get("password") or None,
        }
    elif delivery == "wireguard":
        branded = branded_url(service, cfg)
        view["subscription_url"] = None
        view["download_url"] = f"{branded}?download=1" if branded else None
    return view


def _sub_formats(
    service: Service, link: str | None, cfg: dict[str, Any] | None = None
) -> list[dict[str, str]]:
    """The customer's link in each client format this panel serves (F-32).

    Only the shop's branded link takes a format: the panel's own address is never built here.
    """
    from paurubot.panels.registry import formats_of
    from paurubot.provisioning.subscription import branded_url

    if not link or service.panel is None or link != branded_url(service, cfg):
        return []
    return [{"format": fmt, "url": f"{link}?format={fmt}"} for fmt in formats_of(service.panel.kind)]


async def _referral_rewards(session: Any, customer: Customer, cfg: dict[str, Any]) -> dict[str, Any]:
    """Whether invites pay cash, a config or both, and the config progress when they do."""
    from paurubot.core import referral_rewards

    if not referral_rewards.config_on(cfg):
        return {"cash": True, "config": None}
    given = await referral_rewards.reward(session, customer.shop_id, cfg)
    state = await referral_rewards.status(session, customer, cfg)
    return {
        "cash": referral_rewards.cash_on(cfg),
        "config": {
            **referral_rewards.view(state, given),
            "counts": cfg["referral_config_counts"],
        }
        if given is not None
        else None,
    }


def _service_base(service: Service, cfg: dict[str, Any] | None = None) -> dict[str, Any]:
    return {
        "id": service.id,
        "volume_muted": service.volume_muted,
        "label": service.label or service.panel_username,
        "username": service.panel_username,
        "status": service.status.value,
        "is_trial": service.is_trial,
        "data_limit": service.data_limit,
        "used_bytes": service.used_bytes,
        "expire_at": _iso(service.expire_at),
        "created_at": _iso(getattr(service, "created_at", None)),
        "plan_days": int(service.plan.days) if service.plan is not None and service.plan.days else None,
        # When the data ran out (SEC-F15); the Mini App keys its "data used up" alert by it.
        "limited_at": _iso(service.limited_at),
        "subscription_url": customer_link(service, cfg) if cfg is not None else service.subscription_url,
        "location": location_name(service.panel.location.title, cfg)
        if service.panel and service.panel.location
        else None,
        "location_id": service.panel.location_id if service.panel else None,
        "plan_id": service.plan_id,
        "panel_id": service.panel_id,
        "extras": _extras(service, cfg),
        "changes": sorted(c for c in ("renew", "upgrade", "revoke") if orders.can_change(service, c)),
        "actions": _actions(service, cfg),
        "access": _access(service),
    }


def _access(service: Service) -> dict[str, Any]:
    """When the service was last online and which app last fetched it (F-11). No addresses here."""
    from paurubot.panels.registry import DRIVERS

    kind = service.panel.kind if service.panel is not None else None
    driver = DRIVERS.get(kind) if kind is not None else None  # type: ignore[call-overload]
    return {
        "online_at": _iso(service.online_at),
        "client": service.sub_client,
        "client_at": _iso(service.sub_fetched_at),
        "devices": bool(getattr(driver, "supports_ips", False)),
    }


def _actions(service: Service, cfg: dict[str, Any] | None) -> list[str]:
    """What the customer may do to the service itself, as in the bot (F-03); the routes re-check."""
    if cfg is None or service.status == ServiceStatus.DELETED:
        return []
    actions = []
    if cfg.get("self_delete_enabled"):
        actions.append("cancel")
    if cfg.get("move_enabled") and not service.is_trial and service.status in orders.MOVABLE:
        actions.append("move")
    return actions


def _extras(service: Service, cfg: dict[str, Any] | None) -> dict[str, Any] | None:
    if cfg is None:
        return None
    gb, days = orders.service_extras(cfg, service)
    if gb is None and days is None:
        return None
    return {
        "gb_price": gb,
        "day_price": days,
        "gb_choices": orders.extra_choices(cfg, "gb"),
        "day_choices": orders.extra_choices(cfg, "day"),
    }


async def _priced_view(ctx: Any, plan: Plan) -> dict[str, Any]:
    from paurubot.core import resale
    from paurubot.core import settings as shop_settings
    from paurubot.core.panel_pricing import fx_base_price

    listed = await resale.list_price(ctx.session, plan, ctx.shop.id)
    if listed == plan.price:
        listed = fx_base_price(await shop_settings.load(ctx.session, ctx.shop.id), plan)
    view = plan_view(plan, (await pricing.plan_quote(ctx.session, ctx.customer, plan.id, listed)).amount)
    view["base_price"] = listed
    return view


def plan_view(plan: Plan, price: int) -> dict[str, Any]:
    return {
        "id": plan.id,
        "title": plan.title,
        "description": plan.description,
        "days": plan.days,
        "data_gb": plan.data_gb,
        "price": price,
        "base_price": plan.price,
        "category_id": plan.category_id,
        "location_id": plan.location_id or (plan.panel.location_id if plan.panel else None),
        "panel_id": plan.panel_id,
        "renewable": plan.renewable,
        "on_hold": plan.on_hold,
        "emoji": (plan.button_style or {}).get("emoji") or None,
        "badge": (plan.button_style or {}).get("badge") or None,
    }


def order_view(order: Order) -> dict[str, Any]:
    return {
        "id": order.id,
        "kind": order.kind.value,
        "status": order.status.value,
        "base_price": order.base_price,
        "reseller_discount": order.reseller_discount,
        "code_discount": order.code_discount,
        **({"surprise": True} if (order.params or {}).get("surprise") else {}),
        "amount": order.amount,
        "service_id": order.service_id,
        "plan_id": order.plan_id,
        "params": {
            k: v
            for k, v in (order.params or {}).items()
            if k
            in {
                "extra_gb",
                "extra_days",
                "credit",
                "label",
                "custom",
                "queued",
                "queued_until",
                "queued_start_at",
                "volume_only",
                "fixed_start",
                "follow_expiry",
                "combined_start",
                "national",
                # admin account orders: what they add, the renewal they give, whether codes apply
                "gb",
                "days",
                "users",
                "renew",
                "discounts",
            }
        },
        "expires_at": _iso(order.expires_at),
    }


_TAG = re.compile(r"<[^>]*>")
_LEADING = re.compile(r"^[^\w(]+")


async def _payment_labels(ctx: WebApp, methods: list[str]) -> dict[str, str]:
    """The bot's own button text for each payment method the shop edited (`btn_pay_<method>`),
    without HTML or the leading emoji; methods left as shipped keep the Mini App's own names."""
    from paurubot.bot.context import allowed_locale

    locale = allowed_locale(ctx.customer.locale, ctx.shop, ctx.cfg)
    edited = (await i18n.load_overrides(ctx.session, ctx.shop.id)).get(locale, {})
    labels: dict[str, str] = {}
    for method in methods:
        text = edited.get(f"btn_pay_{method}")
        if text:
            clean = _LEADING.sub("", _TAG.sub("", text)).strip()[:64]
            if clean:
                labels[method] = clean
    return labels


async def _tonpay_available(ctx: WebApp) -> bool:
    from paurubot.payments.tonpay_custom_runtime import available

    return await available(ctx.session, ctx.customer)


@router.get("/me")
async def me(ctx: WebApp) -> dict[str, Any]:
    from paurubot.bot.context import allowed_locale

    customer, cfg = ctx.customer, ctx.cfg
    balance = await wallet_balance(ctx.session, ctx.shop.id, customer.id)
    trial_reason = await trials.eligibility(ctx.session, customer)
    _, trial_rules = await trials.effective_rules(ctx.session, ctx.shop.id)
    trial_choose = bool(trial_rules.get("trial_choose_panel"))
    trial_panels = await trials.options(ctx.session, customer) if trial_reason is None else []
    trial_limits = (
        trials.panel_trial_limits(trial_rules, trial_panels[0])
        if trial_panels
        else {
            "days": int(trial_rules["trial_days"] or 1),
            "hours": int(trial_rules.get("trial_hours") or 0),
            "gb": int(trial_rules["trial_gb"] or 1),
            "mb": int(trial_rules.get("trial_mb") or 0),
        }
    )
    profile = customer.reseller_profile
    locale = allowed_locale(customer.locale, ctx.shop, cfg)
    return {
        "id": customer.id,
        "telegram_id": customer.telegram_id,
        "name": customer.first_name,
        "username": customer.username,
        "locale": locale,
        "balance": balance,
        "currency": ctx.shop.currency,
        "shop": {
            "title": ctx.shop.title,
            "bot_username": ctx.shop.bot_username,
            "support": cfg["support_username"] or None,
            # A dedicated bot follows the main shop's language: nothing to switch there (OPB).
            "languages": [locale] if cfg.get("own_bot") else cfg["languages"],
            "brand": brand.view(cfg),
            "allow_mode": cfg.get("miniapp_allow_mode", True),
            "allow_palette": cfg.get("miniapp_allow_palette", False),
        },
        "partner_apply": getattr(ctx.shop, "parent_id", None) is None
        and bool(cfg.get("partner_program_enabled", True)),
        "reseller_badge": bool(cfg.get("show_reseller_badge") and customer.is_reseller),
        "rates": (
            {"usdt": int(cfg.get("usdt_rate") or 0), "trx": int(cfg.get("trx_rate") or 0)}
            if cfg.get("fx_ticker_enabled") and (cfg.get("usdt_rate") or cfg.get("trx_rate"))
            else None
        ),
        "trial": {
            "available": trial_reason is None,
            "reason": trial_reason,
            "days": trial_limits["days"],
            "hours": trial_limits["hours"],
            "gb": trial_limits["gb"],
            "mb": trial_limits["mb"],
            "choose_panel": trial_choose,
            "panels": [
                {
                    "id": p.id,
                    "name": p.name,
                    "location": location_name(p.location.title, cfg) if p.location else None,
                    "flag": p.location.flag if p.location else None,
                    **trials.panel_trial_limits(trial_rules, p),
                }
                for p in trial_panels
            ],
        },
        "referral": {
            "enabled": bool(cfg["referral_enabled"]),
            "percent": cfg["referral_percent"],
            "count": await customers.referral_count(ctx.session, customer.id),
            **await _referral_rewards(ctx.session, customer, cfg),
        },
        "reseller": {
            "active": bool(profile and profile.is_current),
            "discount_percent": profile.discount_percent if profile else 0,
        },
        "panel_accounts": await panel_accounts.available(ctx.session, customer),
        "extras": {
            "enabled": bool(cfg["extras_enabled"]),
            "gb_price": cfg["extra_gb_price"],
            "day_price": cfg["extra_day_price"],
            "upgrade": bool(cfg["upgrade_enabled"]),
            "renew_queue": bool(cfg["renew_queue_when_active"]),
        },
        "payment_methods": (methods := await payments.available(ctx.session, ctx.shop.id, customer)),
        # Gateway names the shop renamed in its bot texts, so the Mini App says what the bot says.
        "payment_labels": await _payment_labels(ctx, [*methods, "tonpay_custom", "wallet"]),
        "topup_bounds": list(await payments.topup_bounds(ctx.session, customer)),
        "tonpay_custom_available": await _tonpay_available(ctx),
        "staff": await webapp_staff.describe(ctx),
        "preferences": marketing.view(customer),
        "profile": customer_preferences.profile_view(customer),
        "alerts_muted": customer.alerts_muted,
        "alert_policy": alert_policy.service_alert_policy(cfg),
        "maintenance": not bool(cfg.get("bot_enabled", True)),
        "discounts_enabled": bool(cfg.get("discounts_enabled", True)),
        "gateway_vpn_off_reminder": bool(cfg.get("gateway_vpn_off_reminder", True)),
    }


@router.get("/help")
async def customer_help_view(ctx: WebApp) -> dict[str, Any]:
    return customer_help.view(ctx.cfg, bot_username=ctx.shop.bot_username)


@router.get("/join")
async def join_channels(ctx: WebApp) -> dict[str, Any]:
    """Channels a customer must join before the rest of the Mini App answers (GRW-07)."""
    rows = list(
        await ctx.session.scalars(
            select(ForcedChannel)
            .where(ForcedChannel.shop_id == ctx.shop.id, ForcedChannel.is_active.is_(True))
            .order_by(ForcedChannel.sort, ForcedChannel.id)
        )
    )
    return {"channels": [{"title": row.title, "url": row.url} for row in rows]}


@router.post("/join/check")
async def join_check(ctx: WebApp) -> dict[str, Any]:
    """Ask Telegram again after the customer joined; the answer is never cached."""
    await forget_join_cache(ctx.shop.id, ctx.customer.telegram_id)
    missing = await forced_gate(ctx.session, ctx.shop, ctx.customer)
    return {
        "ok": not missing,
        "channels": [{"title": row.title, "url": row.url} for row in missing],
    }


class MarketingBody(BaseModel):
    model_config = ConfigDict(extra="forbid")
    marketing_opt_out: StrictBool


@router.post("/me/marketing")
async def set_marketing(body: MarketingBody, ctx: WebApp) -> dict[str, Any]:
    return await marketing.set_preference(
        ctx.session, ctx.customer, opt_out=body.marketing_opt_out, source="miniapp"
    )


class AlertPreferencesBody(BaseModel):
    model_config = ConfigDict(extra="forbid")
    alerts_muted: StrictBool


@router.post("/services/{service_id}/volume-alert")
async def volume_alert(service_id: int, body: AlertPreferencesBody, ctx: WebApp) -> dict[str, Any]:
    from paurubot.core.customer_preferences import set_volume_alert

    service = await set_volume_alert(ctx.session, ctx.customer, service_id, body.alerts_muted)
    if service is None:
        raise HTTPException(status_code=404, detail="service_not_found")
    return {"service": service_view(service, ctx.cfg)}


@router.post("/me/alerts")
async def set_alert_preferences(body: AlertPreferencesBody, ctx: WebApp) -> dict[str, bool]:
    return await customer_preferences.set_alerts(ctx.session, ctx.customer, muted=body.alerts_muted)


class LocaleBody(BaseModel):
    model_config = ConfigDict(extra="forbid")
    locale: str = Field(max_length=8)


@router.post("/me/locale")
async def set_locale(body: LocaleBody, ctx: WebApp) -> dict[str, Any]:
    if body.locale not in (ctx.cfg["languages"] or []) or ctx.cfg.get("own_bot"):
        raise HTTPException(status_code=400, detail="unsupported_locale")
    ctx.customer.locale = body.locale
    return {"locale": body.locale}


async def _category_views(ctx: WebApp, categories: list[Category]) -> list[dict[str, Any]]:
    """One flat row of categories; a subcategory carries its category: «VOLUME › PER-USER»."""
    from paurubot.core import category_tree

    names = await category_tree.labels(ctx.session, categories)
    return [{"id": c.id, "title": names[c.id]} for c in categories]


@router.get("/catalog")
async def catalog_view(ctx: WebApp) -> dict[str, Any]:
    plans = await catalog.plans(ctx.session, ctx.shop.id, ctx.customer)
    loc_ids = {p.location_id or (p.panel.location_id if p.panel else None) for p in plans} - {None}
    cat_ids = {p.category_id for p in plans} - {None}
    locations = list(
        await ctx.session.scalars(
            select(Location)
            .where(Location.id.in_(loc_ids), Location.is_active.is_(True))
            .order_by(Location.sort)
        )
    )
    categories = list(
        await ctx.session.scalars(
            select(Category)
            .where(Category.id.in_(cat_ids), Category.is_active.is_(True))
            .order_by(Category.sort)
        )
    )
    return {
        "locations": [
            {"id": loc.id, "title": location_name(loc.title, ctx.cfg), "flag": loc.flag} for loc in locations
        ],
        "categories": await _category_views(ctx, categories),
        "plans": [await _priced_view(ctx, p) for p in plans],
        "custom": _custom_offer(ctx),
    }


def _custom_offer(ctx: WebApp) -> dict[str, Any] | None:
    cfg = ctx.cfg
    if not cfg["custom_buy_enabled"] or not (cfg["custom_panel_id"] or cfg["custom_location_id"]):
        return None
    percent = pricing.reseller_percent(ctx.customer)
    return {
        **orders.custom_limits(cfg),
        "gb_price": int(cfg["custom_gb_price"]),
        "day_price": int(cfg["custom_day_price"]),
        "base_price": int(cfg["custom_base_price"]),
        "discount_percent": percent,
    }


def account_plan_view(plan: AccountPlan) -> dict[str, Any]:
    return {
        "id": plan.id,
        "title": plan.title,
        "description": plan.description,
        "category_id": plan.category_id,
        "data_gb": plan.data_gb,
        "max_users": plan.max_users,
        "days": plan.days,
        "price": int(plan.price),
        "gb_price": int(plan.gb_price),
        "user_price": int(plan.user_price),
        "day_price": int(plan.day_price),
    }


def account_view(account: PanelAccount) -> dict[str, Any]:
    plan = account.plan
    return {
        "id": account.id,
        "username": account.username,
        "status": account.status,
        "data_limit": account.data_limit,
        "used_bytes": account.used_bytes,
        "max_users": account.max_users,
        "users_count": account.users_count,
        "expire_at": _iso(account.expire_at),
        "plan_title": plan.title if plan else None,
        "price": int(plan.price) if plan else 0,
        "gb_price": int(plan.gb_price) if plan else 0,
        "user_price": int(plan.user_price) if plan else 0,
        # Extra days: priced by the plan, and only for an account with an end date.
        "day_price": int(plan.day_price) if plan and panel_accounts.can_buy_days(account, plan) else 0,
        "login_url": panel_accounts.login_url(account),
        # How a renewal is sold: the plan itself, ready-made packages, and/or a custom size.
        "renew": {
            "allowed": plan.renewable,  # an archived plan only stops new sales
            "plain": panel_accounts.plain_renewal(plan),
            "packages": panel_accounts.renew_packages(plan),
            "custom": panel_accounts.custom_renewal(plan),
            "quota": plan.data_gb > 0,
            "day_price": int(plan.day_price),
            "gb_price": int(plan.gb_price),
        }
        if plan is not None
        else None,
        # Auto-renewal from the wallet: on/off, its choice, and the choices the plan offers.
        "auto_renew": {
            "on": account_auto_renew.is_on(account),
            "choice": {k: v for k, v in (account.auto_renew or {}).items() if k == "package"},
            "choices": account_auto_renew.choices(account),
            "stopped": (account.auto_renew or {}).get("stopped"),
        },
    }


@router.get("/account-plans")
async def account_plans_view(ctx: WebApp) -> dict[str, Any]:
    """The panel admin plans the customer buys from (TEN-14) and whether they are sold at all."""
    items = await panel_accounts.plans(ctx.session, ctx.shop.id, ctx.customer)
    return {
        "available": await panel_accounts.available(ctx.session, ctx.customer),
        "plans": [account_plan_view(p) for p in items],
        "categories": await _category_views(ctx, await panel_accounts.categories(ctx.session, items)),
    }


@router.get("/accounts")
async def accounts_view(ctx: WebApp) -> dict[str, Any]:
    return {
        "available": await panel_accounts.available(ctx.session, ctx.customer),
        "items": [account_view(a) for a in await panel_accounts.accounts_of(ctx.session, ctx.customer)],
    }


async def _own_account(ctx: WebApp, account_id: int) -> PanelAccount:
    account = await panel_accounts.owned(ctx.session, ctx.customer, account_id)
    if account is None:
        raise HTTPException(status_code=404, detail="account_not_found")
    return account


@router.get("/accounts/{account_id}")
async def account_detail(account_id: int, ctx: WebApp) -> dict[str, Any]:
    account = await _own_account(ctx, account_id)
    bounds = await panel_accounts.extra_bounds(ctx.session, ctx.shop.id, account.plan)
    return {
        "account": account_view(account),
        # How much extra traffic or time one order may buy: {"gb": [least, most], "days": [...]}.
        "limits": {unit: list(pair) for unit, pair in bounds.items()},
    }


@router.get("/accounts/{account_id}/login")
async def account_login(account_id: int, ctx: WebApp) -> dict[str, Any]:
    """The dashboard URL, the username and the password — the same as the bot's login message."""
    account = await _own_account(ctx, account_id)
    return {
        "url": panel_accounts.login_url(account),
        "username": account.username,
        "password": panel_accounts.password_of(account),
    }


class AccountAutoRenewBody(BaseModel):
    enabled: bool
    package: int | None = Field(default=None, ge=0, le=50)


@router.post("/accounts/{account_id}/auto-renew")
async def account_auto_renew_set(account_id: int, body: AccountAutoRenewBody, ctx: WebApp) -> dict[str, Any]:
    account = await _own_account(ctx, account_id)
    if body.enabled:
        try:
            await account_auto_renew.enable(
                ctx.session, account, {"package": body.package} if body.package is not None else {}
            )
        except account_auto_renew.AutoRenewError as exc:
            raise HTTPException(status_code=400, detail=exc.key) from exc
    else:
        await account_auto_renew.disable(ctx.session, account)
    await ctx.session.commit()
    return {"account": account_view(account)}


@router.post("/accounts/{account_id}/refresh")
async def account_refresh(account_id: int, ctx: WebApp) -> dict[str, Any]:
    account = await _own_account(ctx, account_id)
    try:
        await panel_accounts.refresh(ctx.session, account)
    except (PanelError, panel_accounts.ProvisionError) as exc:
        raise HTTPException(status_code=503, detail="panel_down") from exc
    await ctx.session.commit()
    return {"account": account_view(account)}


class OrderBody(BaseModel):
    intent_key: str | None = Field(default=None, min_length=8, max_length=128, pattern=r"^[A-Za-z0-9._:-]+$")
    kind: Literal[
        "purchase",
        "renew",
        "extra_volume",
        "extra_days",
        "upgrade",
        "move",
        "account_purchase",
        "account_renew",
        "account_gb",
        "account_users",
        "account_days",
    ]
    plan_id: int | None = None
    service_id: int | None = None
    extra_gb: int = Field(default=0, ge=0, le=10_000)
    extra_days: int = Field(default=0, ge=0, le=3650)
    code: str | None = Field(default=None, max_length=32)
    label: str | None = Field(default=None, max_length=48)
    custom_gb: int = Field(default=0, ge=0, le=100_000)
    custom_days: int = Field(default=0, ge=0, le=3650)
    account_plan_id: int | None = None
    account_id: int | None = None
    # GB, days or user slots for the account add-ons
    account_amount: int = Field(default=0, ge=0, le=100_000)
    # An account renewal: one of the plan's packages, or a custom size (custom_days, custom_gb).
    renew_package: int | None = Field(default=None, ge=0, le=50)
    # The location a "move" order takes the service to (F-03).
    location_id: int | None = None
    # Optional custom UTC start date/time for a reserved renewal (SVC-02).
    start_at: datetime | None = None
    volume_only: bool = False
    fixed_start: bool = False
    follow_expiry: bool = False
    combined_start: bool = False


async def _owned_service(ctx: WebApp, service_id: int | None) -> Service | None:
    if not service_id:
        return None
    service = await ctx.session.get(Service, service_id)
    if (
        service is None
        or service.customer_id != ctx.customer.id
        or service.shop_id != ctx.shop.id
        or service.status == ServiceStatus.DELETED
    ):
        raise HTTPException(status_code=404, detail="service_not_found")
    return service


async def _require_shop_open(ctx: WebApp) -> None:
    """Block customer purchases/topups while the shop is in maintenance mode; staff stay allowed."""
    if bool(ctx.cfg.get("bot_enabled", True)):
        return
    from paurubot.bot.context import resolve_staff

    if await resolve_staff(ctx.session, ctx.shop.id, ctx.customer.telegram_id) is None:
        raise HTTPException(status_code=503, detail="shop_maintenance")


@router.post("/orders")
async def create_order(body: OrderBody, ctx: WebApp) -> dict[str, Any]:
    await _require_shop_open(ctx)
    try:
        if body.intent_key is None:
            order = await _create_order(body, ctx)
        else:
            order = await order_intents.create_once(
                ctx.session,
                ctx.customer,
                body.intent_key,
                body.model_dump(mode="json", exclude={"intent_key"}),
                lambda: _create_order(body, ctx),
            )
    except orders.OrderError as exc:
        status = 409 if exc.key in {"order_intent_conflict", "order_intent_closed"} else 400
        raise HTTPException(status_code=status, detail=exc.key) from exc
    balance = await wallet_balance(ctx.session, ctx.shop.id, ctx.customer.id)
    return {"order": order_view(order), "balance": balance, "due": payments.amount_due(order, balance)}


async def _create_order(body: OrderBody, ctx: WebApp) -> Order:
    kind = OrderKind(body.kind)
    if kind in panel_accounts.KINDS:
        # Panel admin accounts (TEN-14): priced by the account rules; codes where the plan allows.
        return await _account_order(body, ctx, kind)
    plan = None
    if body.plan_id:
        plan = await catalog.get_plan(ctx.session, ctx.shop.id, body.plan_id, ctx.customer)
        if plan is None:
            raise HTTPException(status_code=404, detail="plan_unavailable")
    service = await _owned_service(ctx, body.service_id)
    discounts_on = bool(ctx.cfg.get("discounts_enabled", True))
    code: DiscountCode | None = None
    if body.code:
        if not discounts_on:
            raise HTTPException(status_code=400, detail="discounts_disabled")
        try:
            code = await pricing.lookup_code(ctx.session, ctx.customer, body.code)
        except pricing.DiscountError as exc:
            raise HTTPException(status_code=429, detail=exc.key) from exc
        if code is None:
            raise HTTPException(status_code=400, detail="discount_invalid")
    elif discounts_on:
        code = await pricing.sticky_code(ctx.session, ctx.customer)
    try:
        draft = await orders.draft(
            ctx.session,
            ctx.customer,
            OrderKind(body.kind),
            plan=plan,
            service=service,
            extra_gb=body.extra_gb,
            extra_days=body.extra_days,
            label=body.label,
            custom_gb=body.custom_gb if body.kind == "purchase" and not plan else 0,
            custom_days=body.custom_days if body.kind == "purchase" and not plan else 0,
            move_to=await _move_panel(ctx, service, body.location_id) if body.kind == "move" else None,
            volume_only=body.volume_only,
            fixed_start=body.fixed_start,
            follow_expiry=body.follow_expiry,
            combined_start=body.combined_start,
            start_at=body.start_at if body.kind == "renew" else None,
        )
        try:
            order = await orders.create(ctx.session, ctx.customer, draft, code=code, source="webapp")
        except pricing.DiscountError:
            if body.code:
                raise
            order = await orders.create(ctx.session, ctx.customer, draft, source="webapp")
    except (orders.OrderError, pricing.DiscountError) as exc:
        raise HTTPException(status_code=400, detail=exc.key) from exc
    return order


async def _account_order(body: OrderBody, ctx: WebApp, kind: OrderKind) -> Order:
    """Draft, price and store one panel-account order (TEN-14)."""
    plan_arg = None
    account_arg = None
    amount = 0
    if kind == OrderKind.ACCOUNT_PURCHASE:
        plan_arg = (
            await panel_accounts.plan_for(ctx.session, ctx.shop.id, body.account_plan_id, ctx.customer)
            if body.account_plan_id
            else None
        )
        if plan_arg is None:
            raise HTTPException(status_code=404, detail="plan_unavailable")
    else:
        account_arg = (
            await panel_accounts.owned(ctx.session, ctx.customer, body.account_id)
            if body.account_id
            else None
        )
        if account_arg is None:
            raise HTTPException(status_code=404, detail="account_not_found")
        amount = body.account_amount
    try:
        draft = await panel_accounts.draft(
            ctx.session,
            ctx.customer,
            kind,
            plan=plan_arg,
            account=account_arg,
            amount=amount,
            package=body.renew_package,
            renew_days=body.custom_days if kind == OrderKind.ACCOUNT_RENEW else 0,
            renew_gb=body.custom_gb if kind == OrderKind.ACCOUNT_RENEW else 0,
        )
        code: DiscountCode | None = None
        if body.code:
            if not bool(ctx.cfg.get("discounts_enabled", True)):
                raise HTTPException(status_code=400, detail="discounts_disabled")
            if not draft.params.get("discounts"):
                raise HTTPException(status_code=400, detail="discount_not_for_this_plan")
            try:
                code = await pricing.lookup_code(ctx.session, ctx.customer, body.code)
            except pricing.DiscountError as exc:
                raise HTTPException(status_code=429, detail=exc.key) from exc
            if code is None:
                raise HTTPException(status_code=400, detail="discount_invalid")
        return await orders.create(ctx.session, ctx.customer, draft, code=code, source="webapp")
    except pricing.DiscountError as exc:
        raise HTTPException(status_code=400, detail=exc.key) from exc
    except orders.OrderError as exc:
        raise HTTPException(status_code=400, detail=exc.key) from exc


async def _own_order(ctx: WebApp, order_id: int) -> Order:
    order = await ctx.session.get(Order, order_id)
    if order is None or order.customer_id != ctx.customer.id or order.shop_id != ctx.shop.id:
        raise HTTPException(status_code=404, detail="order_not_found")
    return order


@router.get("/orders/{order_id}")
async def get_order(order_id: int, ctx: WebApp) -> dict[str, Any]:
    return {"order": order_view(await _own_order(ctx, order_id))}


@router.get("/orders/{order_id}/renewal-preview")
async def get_renewal_preview(order_id: int, ctx: WebApp) -> dict[str, Any]:
    order = await _own_order(ctx, order_id)
    try:
        return await renewal_preview.for_order(ctx.session, ctx.customer, order)
    except orders.OrderError as exc:
        status = 404 if exc.key in {"order_not_found", "service_not_found"} else 409
        raise HTTPException(status_code=status, detail=exc.key) from exc


class PayBody(BaseModel):
    method: str = Field(min_length=2, max_length=32, pattern=r"^[a-z0-9_]+$")


async def _payment_view(ctx: WebApp, started: payments.Started) -> dict[str, Any]:
    payment, checkout = started.payment, started.checkout
    view: dict[str, Any] = {"payment_id": payment.id, "provider": payment.provider, "amount": payment.amount}
    help_text = await payments.method_help(ctx.session, payment.shop_id, payment.provider)
    if help_text:  # Foxima parity: the shop's own words for this method
        view["help"] = help_text
    if payment.provider == "card":
        view["accounts"] = checkout.instructions.get("accounts", [])
    elif payment.provider == "stars" and checkout.instructions.get("invoice_link"):
        # Durable order checkout already created this link once. A response retry
        # must not ask Telegram to generate another independently payable link.
        view["invoice_link"] = checkout.instructions["invoice_link"]
    elif payment.provider == "stars":
        from aiogram.types import LabeledPrice

        from paurubot.notifications.telegram import bot_for

        # The shop's own bot: a reseller bot's customer paying the main bot would not be credited,
        # since the main bot looks the payer up in its own shop.
        bot = await bot_for(payment.shop_id)
        if bot is None:
            raise HTTPException(status_code=503, detail="gateway_error")
        view["invoice_link"] = await bot.create_invoice_link(
            title="Top-up",
            description=f"Payment #{payment.id}",
            payload=str(checkout.instructions["payload"]),
            currency="XTR",
            prices=[LabeledPrice(label="Top-up", amount=int(checkout.instructions["stars"]))],
        )
    elif payment.provider in NETWORKS:
        view["crypto"] = {
            key: checkout.instructions.get(key)
            for key in ("network", "label", "address", "amount", "memo", "expires_at")
        }
    elif checkout.redirect_url:
        view["redirect_url"] = checkout.redirect_url
        if exact := payments.exact_rial(payment):
            view["pay_amount_rial"] = exact
        else:
            view["pay_amount"] = payments.amount_to_pay(payment)
    return view


@router.post("/orders/{order_id}/pay")
async def pay_order(order_id: int, body: PayBody, ctx: WebApp) -> dict[str, Any]:
    await _require_shop_open(ctx)
    order = await _own_order(ctx, order_id)
    if order.status != OrderStatus.PENDING:
        raise HTTPException(status_code=409, detail="order_expired")
    if body.method == "wallet":
        try:
            await orders.settle_from_wallet(ctx.session, order.id)
        except orders.OrderError as exc:
            raise HTTPException(status_code=400, detail=exc.key) from exc
        return {"order": order_view(order)}
    try:
        started = await order_checkout.start(ctx.session, ctx.customer, order, body.method)
    except PaymentError as exc:
        status = (
            409 if exc.key in {"payment_intent_conflict", "payment_intent_closed", "order_expired"} else 400
        )
        raise HTTPException(status_code=status, detail=exc.key) from exc
    await ctx.session.refresh(order)
    await ctx.session.commit()
    return {"order": order_view(order), "payment": await _payment_view(ctx, started)}


@router.post("/orders/{order_id}/cancel")
async def cancel_order(order_id: int, ctx: WebApp) -> dict[str, Any]:
    order = await _own_order(ctx, order_id)
    await orders.cancel(ctx.session, order.id, ctx.customer.id)
    return {"ok": True}


class TopupBody(BaseModel):
    amount: int = Field(gt=0, le=10**12)
    method: str = Field(min_length=2, max_length=32, pattern=r"^[a-z0-9_]+$")
    intent_key: str | None = Field(default=None, min_length=8, max_length=128, pattern=r"^[A-Za-z0-9._:-]+$")


@router.post("/wallet/topup")
async def topup(body: TopupBody, ctx: WebApp) -> dict[str, Any]:
    await _require_shop_open(ctx)
    try:
        started = await payments.start(
            ctx.session, ctx.customer, body.method, body.amount, idempotency_key=body.intent_key
        )
    except PaymentError as exc:
        status = 409 if exc.key in {"payment_intent_conflict", "payment_intent_closed"} else 400
        raise HTTPException(status_code=status, detail=exc.key) from exc
    await ctx.session.commit()
    return {"payment": await _payment_view(ctx, started)}


class GiftBody(BaseModel):
    code: str = Field(min_length=1, max_length=32)


@router.post("/wallet/gift")
async def redeem_gift(body: GiftBody, ctx: WebApp) -> dict[str, Any]:
    from paurubot.core import gifts

    try:
        amount = await gifts.redeem(ctx.session, ctx.customer, body.code)
    except gifts.GiftError as exc:
        await ctx.session.rollback()
        raise HTTPException(status_code=400, detail=exc.key) from exc
    await ctx.session.commit()
    return {"amount": amount, "balance": await wallet_balance(ctx.session, ctx.shop.id, ctx.customer.id)}


@router.post("/payments/{payment_id}/receipt")
async def upload_receipt(
    payment_id: int,
    ctx: WebApp,
    file: UploadFile = File(...),
    expected_revision: Annotated[str | None, Form(pattern=r"^[a-f0-9]{64}$")] = None,
) -> dict[str, Any]:
    # Preserve initial legacy uploads, but a correction requires the revision of its instruction.
    result = await webapp_receipts.submit_upload(
        payment_id, ctx, file, expected_revision=expected_revision, allow_legacy_initial=True
    )
    return {"status": result["status"]}


async def _store_receipt(ctx: WebApp, data: bytes) -> str | None:
    """Store with the same shop bot used to deliver the photo to its staff reviewers."""
    from aiogram.types import BufferedInputFile

    from paurubot.notifications import telegram

    try:
        message = await telegram.send_photo(
            ctx.customer.telegram_id,
            BufferedInputFile(data, "receipt.jpg"),
            shop_id=ctx.shop.id,
            disable_notification=True,
        )
    except Exception:
        log.warning("could not store receipt image for customer %s", ctx.customer.id)
        return None
    return message.photo[-1].file_id if message is not None and message.photo else None


@router.get("/payments/{payment_id}")
async def payment_status(payment_id: int, ctx: WebApp) -> dict[str, Any]:
    payment = await ctx.session.get(Payment, payment_id)
    if payment is None or payment.customer_id != ctx.customer.id or payment.shop_id != ctx.shop.id:
        raise HTTPException(status_code=404, detail="payment_not_found")
    return {
        "id": payment.id,
        "status": payment.status.value,
        "amount": payment.amount,
        "fulfilled": payment.fulfilled_at is not None,
        "provider": payment.provider,
        "order_id": payment.order_id,
    }


@router.post("/payments/{payment_id}/recheck")
async def recheck_payment(payment_id: int, ctx: WebApp) -> dict[str, Any]:
    """Let the customer trigger a rate-limited status check against a polling gateway."""
    from paurubot import kv

    payment = await ctx.session.get(Payment, payment_id)
    if payment is None or payment.customer_id != ctx.customer.id or payment.shop_id != ctx.shop.id:
        raise HTTPException(status_code=404, detail="payment_not_found")
    allowed, _ = await kv.hit(f"payrecheck:{ctx.customer.id}:{payment_id}", 6, 60)
    if not allowed:
        raise HTTPException(status_code=429, detail="rate_limited")
    prov = payments.PROVIDERS.get(payment.provider)
    recheckable = payment.status == PaymentStatus.PENDING or (
        payment.status == PaymentStatus.EXPIRED
        and payment.expires_at is not None
        and payment.expires_at > utcnow() - payments.LATE_CREDIT
    )
    if recheckable and prov is not None and getattr(prov, "polls", False) and payment.provider_ref:
        try:
            ok = await payments.verify(ctx.session, payment.id, {"source": "customer_recheck"})
        except PaymentError:
            ok = False
        await ctx.session.commit()
        if ok:
            await payments.fulfill_one(ctx.session, payment.id)
        await ctx.session.refresh(payment)
    return {
        "id": payment.id,
        "status": payment.status.value,
        "amount": payment.amount,
        "fulfilled": payment.fulfilled_at is not None,
        "provider": payment.provider,
        "order_id": payment.order_id,
        "checked": True,
    }


@router.get("/wallet/history")
async def history(ctx: WebApp, before: int | None = None) -> dict[str, Any]:
    rows = await wallet.history(ctx.session, ctx.shop.id, ctx.customer.id, limit=20, before_id=before)
    return {
        "items": [
            {
                "id": e.id,
                "amount": e.amount,
                "balance_after": e.balance_after,
                "kind": "reversal" if j.kind.startswith("reversal:") else j.kind.split(":")[-1],
                "created_at": _iso(e.created_at),
            }
            for e, j in rows
        ]
    }


@router.get("/services")
async def services(
    ctx: WebApp,
    limit: int | None = Query(None, ge=1, le=50),
    before: int | None = Query(None, ge=1, le=2**63 - 1),
    q: str | None = Query(None, max_length=120),
    status: ServiceStatus | None = None,
    group: int | None = Query(None, ge=0, le=2**31 - 1),
) -> dict[str, Any]:
    from paurubot.api import service_pages

    if status == ServiceStatus.DELETED:
        raise HTTPException(status_code=422, detail="unsupported_service_status")
    # Preserve existing unparameterized Home/derived-alert clients. Explicit paging/search
    # is bounded; silently truncating legacy callers would drop their older service alerts.
    paged = any(value is not None for value in (limit, before, q, status, group))
    rows, next_before = await service_pages.read(
        ctx.session,
        ctx.shop.id,
        ctx.customer.id,
        limit=(limit or 20) if paged else None,
        before=before,
        query=q,
        status=status,
        group=group,
    )
    result: dict[str, Any] = {"items": [service_view(s, ctx.cfg) for s in rows]}
    if paged:
        result["next_before"] = next_before
    return result


@router.post("/referral/claim")
async def referral_claim(ctx: WebApp) -> dict[str, Any]:
    """Take one reward config for counted invites; it is made and delivered like any purchase."""
    from paurubot.core import referral_rewards

    try:
        order = await referral_rewards.claim(ctx.session, ctx.customer, ctx.cfg)
    except referral_rewards.RewardError as exc:
        raise HTTPException(status_code=409, detail=exc.key) from exc
    await ctx.session.commit()
    return {"order_id": order.id, **await _referral_rewards(ctx.session, ctx.customer, ctx.cfg)}


@router.get("/services/groups")
async def service_groups(ctx: WebApp) -> dict[str, Any]:
    """How many services the customer has in each location (F-19); the list filters by `group`."""
    from paurubot.api import service_pages

    groups = await service_pages.groups(ctx.session, ctx.shop.id, ctx.customer.id)
    for group in groups:
        if isinstance(group["title"], str):
            group["title"] = location_name(group["title"], ctx.cfg)
    return {"groups": groups}


@router.get("/services/{service_id}")
async def service_detail(service_id: int, ctx: WebApp, refresh: bool = False) -> dict[str, Any]:
    service = await _owned_service(ctx, service_id)
    assert service is not None
    if refresh:
        try:
            await lifecycle.refresh(ctx.session, service)
        except PanelError:
            pass
    return {"service": service_view(service, ctx.cfg)}


DEVICES_RATE = 6  # live address reads per service per minute


@router.get("/services/{service_id}/devices")
async def service_devices(service_id: int, ctx: WebApp) -> dict[str, Any]:
    """The addresses the service is connected from right now, masked (F-11).

    Read live from the panel and never stored here: the stored list belongs to the device-limit
    notice (JOB-03), and this read must not shift what that notice compares against.
    """
    from paurubot import kv
    from paurubot.panels.registry import driver_for
    from paurubot.provisioning.ipwatch import mask

    service = await _owned_service(ctx, service_id)
    assert service is not None
    panel = await ctx.session.get(Panel, service.panel_id)
    if panel is None:
        raise HTTPException(status_code=404, detail="service_not_found")
    try:
        driver = await driver_for(panel)
    except PanelError as exc:
        raise HTTPException(status_code=503, detail="panel_unavailable") from exc
    if not driver.supports_ips:
        raise HTTPException(status_code=409, detail="devices_unsupported")
    allowed, _ = await kv.hit(f"devices:{service.id}", DEVICES_RATE, 60)
    if not allowed:
        raise HTTPException(status_code=429, detail="rate_limited")
    try:
        addresses = await driver.client_ips(lifecycle.ref(service))
    except PanelError as exc:
        raise HTTPException(status_code=503, detail="panel_unavailable") from exc
    return {
        "count": len(addresses),
        "limit": int(service.plan.ip_limit or 0) if service.plan is not None else 0,
        "addresses": [mask(address) for address in addresses[:20]],
    }


@router.get("/services/{service_id}/usage")
async def service_usage(service_id: int, ctx: WebApp, days: int = Query(default=7)) -> dict[str, Any]:
    from paurubot.core import usage_history

    if days not in (7, 30):
        raise HTTPException(status_code=422, detail="unsupported_usage_window")
    service = await _owned_service(ctx, service_id)
    assert service is not None
    # Explicit shop guard in addition to customer ownership; history never queries the panel.
    if service.shop_id != ctx.shop.id:
        raise HTTPException(status_code=404, detail="service_not_found")
    return await usage_history.series(ctx.session, service, days)


@router.get("/services/{service_id}/links")
async def service_links(service_id: int, ctx: WebApp) -> dict[str, Any]:
    service = await _owned_service(ctx, service_id)
    assert service is not None
    from paurubot.panels.config_links import telegram_proxy

    links = await lifecycle.links(ctx.session, service)
    proxies = {str(i): url for i, link in enumerate(links) if (url := telegram_proxy(link))}
    return {"links": links, "telegram_proxies": proxies} if proxies else {"links": links}


@router.post("/services/{service_id}/revoke")
async def service_revoke(service_id: int, ctx: WebApp) -> dict[str, Any]:
    service = await _owned_service(ctx, service_id)
    assert service is not None
    try:
        async with lifecycle.exclusive(ctx.session, service):  # SEC-F09
            await lifecycle.revoke(ctx.session, service)
    except lifecycle.ServiceBusy as exc:
        raise HTTPException(status_code=409, detail="service_busy") from exc
    except PanelError as exc:
        raise HTTPException(status_code=502, detail="panel_error") from exc
    return {"service": service_view(service, ctx.cfg)}


class RenameBody(BaseModel):
    label: str = Field(min_length=1, max_length=48)


@router.post("/services/{service_id}/rename")
async def service_rename(service_id: int, body: RenameBody, ctx: WebApp) -> dict[str, Any]:
    service = await _owned_service(ctx, service_id)
    assert service is not None
    service.label = body.label.strip()
    return {"service": service_view(service, ctx.cfg)}


@router.get("/brand/logo")
async def brand_logo(ctx: WebApp) -> Response:
    """The shop's logo (REF-08): its bot's Telegram profile photo, cached for a few hours."""
    import base64

    from paurubot import kv
    from paurubot.notifications.telegram import bot_for

    if not ctx.cfg.get("miniapp_logo"):
        raise HTTPException(status_code=404, detail="no_logo")
    key = f"brand-logo:{ctx.shop.id}"
    cached = await kv.get_redis().get(key)
    if cached is None:
        cached = "-"  # remembered too, so a bot without a photo is not asked on every open
        bot = await bot_for(ctx.shop.id)
        try:
            if bot is not None:
                me = await bot.get_me()
                photos = await bot.get_user_profile_photos(me.id, limit=1)
                if photos.photos:
                    # The size closest to what the home screen shows, never the full-size original.
                    size = min(photos.photos[0], key=lambda p: abs(p.width - 320))
                    data = await bot.download(size.file_id)
                    raw = data.read() if data else b""
                    if 0 < len(raw) <= brand.LOGO_MAX_BYTES:
                        cached = base64.b64encode(raw).decode()
        except Exception:
            log.warning("logo of shop %s could not be read from Telegram", ctx.shop.id)
            raise HTTPException(status_code=502, detail="telegram_unavailable") from None
        await kv.get_redis().set(key, cached, ex=brand.LOGO_TTL)
    if cached == "-":
        raise HTTPException(status_code=404, detail="no_logo")
    return Response(
        base64.b64decode(cached), media_type="image/jpeg", headers={"Cache-Control": "private, max-age=3600"}
    )


# --- the service's own actions, as in the bot (F-03) --------------------------------------------


async def _move_panel(ctx: WebApp, service: Service | None, location_id: int | None) -> Panel | None:
    """The panel a move goes to: only one of the service's offered destinations."""
    if service is None or not location_id:
        return None
    for location, panel in await orders.move_targets(ctx.session, service):
        if location.id == location_id:
            return panel
    raise HTTPException(status_code=400, detail="move_unavailable")


@router.get("/services/{service_id}/move")
async def move_options(service_id: int, ctx: WebApp) -> dict[str, Any]:
    service = await _owned_service(ctx, service_id)
    assert service is not None
    if "move" not in _actions(service, ctx.cfg):
        raise HTTPException(status_code=409, detail="move_unavailable")
    targets = await orders.move_targets(ctx.session, service)
    return {
        "price": int(ctx.cfg.get("move_price") or 0),
        "targets": [
            {"location_id": loc.id, "title": location_name(loc.title, ctx.cfg), "flag": loc.flag}
            for loc, _panel in targets
        ],
    }


class CancelBody(BaseModel):
    reason: str = Field(default="", max_length=500)


@router.get("/services/{service_id}/cancel")
async def cancel_quote(service_id: int, ctx: WebApp) -> dict[str, Any]:
    """What deleting the service gives back now; the final amount is read again from the panel."""
    from paurubot.core import cancellation

    service = await _owned_service(ctx, service_id)
    assert service is not None
    if not ctx.cfg.get("self_delete_enabled"):
        raise HTTPException(status_code=409, detail="self_delete_off")
    requires_approval = bool(ctx.cfg.get("self_delete_require_approval"))
    pending = (
        await cancellation.pending_for_service(ctx.session, service.id) is not None
        if requires_approval
        else False
    )
    return {
        "refund": await cancellation.quote(ctx.session, ctx.customer, service),
        "requires_approval": requires_approval,
        "pending": pending,
    }


@router.post("/services/{service_id}/cancel")
async def cancel_service(service_id: int, ctx: WebApp, body: CancelBody | None = None) -> dict[str, Any]:
    from paurubot.core import cancellation

    service = await _owned_service(ctx, service_id)
    assert service is not None
    try:
        if ctx.cfg.get("self_delete_require_approval"):
            row = await cancellation.request_cancel(
                ctx.session, ctx.customer, service, reason=body.reason if body is not None else ""
            )
            return {"refund": row.quoted_refund, "pending": True, "request_id": row.id}
        refund = await cancellation.cancel(ctx.session, ctx.customer, service)
    except cancellation.CancelError as exc:
        raise HTTPException(status_code=409, detail=exc.key) from exc
    except PanelError as exc:
        raise HTTPException(status_code=502, detail="panel_busy") from exc
    return {"refund": refund, "pending": False}


class TrialBody(BaseModel):
    panel_id: int | None = Field(default=None, ge=1)


@router.post("/trial")
async def trial(ctx: WebApp, body: TrialBody | None = None) -> dict[str, Any]:
    await _require_shop_open(ctx)
    try:
        order = await trials.request(ctx.session, ctx.customer, panel_id=body.panel_id if body else None)
    except trials.TrialError as exc:
        raise HTTPException(status_code=400, detail=exc.key) from exc
    return {"order": order_view(order)}


# --- support tickets in the Mini App (F-08 / F-14) -----------------------------------------------


def _ticket_view(ticket: Ticket) -> dict[str, Any]:
    return {
        "id": ticket.id,
        "subject": ticket.subject,
        "status": ticket.status.value,
        "department_id": ticket.department_id,
        "created_at": _iso(ticket.created_at),
        "updated_at": _iso(ticket.updated_at),
        "service_id": ticket.service_id,
        "service_context": ticket.service_context,
    }


async def _own_ticket(ctx: WebApp, ticket_id: int, *, lock: bool = False) -> Ticket:
    stmt = select(Ticket).where(
        Ticket.id == ticket_id, Ticket.customer_id == ctx.customer.id, Ticket.shop_id == ctx.shop.id
    )
    if lock:
        stmt = stmt.with_for_update().execution_options(populate_existing=True)
    ticket = await ctx.session.scalar(stmt)
    if ticket is None:
        raise HTTPException(status_code=404, detail="ticket_not_found")
    return ticket


@router.get("/tickets")
async def my_tickets(
    ctx: WebApp,
    before: int | None = Query(None, ge=1, le=2**63 - 1),
    status: TicketStatus | None = None,
    department_id: int | None = Query(None, ge=0, le=2**63 - 1),
) -> dict[str, Any]:
    # Stable ID cursor: updates/replies cannot move a row between pages.
    stmt = select(Ticket).where(Ticket.customer_id == ctx.customer.id, Ticket.shop_id == ctx.shop.id)
    if status is not None:
        stmt = stmt.where(Ticket.status == status)
    if department_id == 0:
        stmt = stmt.where(Ticket.department_id.is_(None))
    elif department_id is not None:
        # Unknown/foreign departments both yield an empty owned page. Even inconsistent
        # historical ticket->department links cannot make a foreign desk filter valid.
        own_desks = select(TicketDepartment.id).where(
            TicketDepartment.shop_id == ctx.shop.id, TicketDepartment.id == department_id
        )
        stmt = stmt.where(Ticket.department_id.in_(own_desks))
    if before is not None:
        stmt = stmt.where(Ticket.id < before)
    rows = list(await ctx.session.scalars(stmt.order_by(Ticket.id.desc()).limit(21)))
    page = rows[:20]
    desks = await tickets.departments(ctx.session, ctx.shop.id)
    owned_history = select(Ticket.department_id).where(
        Ticket.shop_id == ctx.shop.id, Ticket.customer_id == ctx.customer.id
    )
    history_desks = await ctx.session.scalars(
        select(TicketDepartment)
        .where(
            TicketDepartment.shop_id == ctx.shop.id,
            TicketDepartment.is_active.is_(True) | TicketDepartment.id.in_(owned_history),
        )
        .order_by(TicketDepartment.sort, TicketDepartment.id)
    )
    return {
        "intake": ctx.cfg.get("ticket_intake", True),
        "body_max": ctx.cfg.get("ticket_body_max", 3500),
        "items": [_ticket_view(row) for row in page],
        "next_before": page[-1].id if len(rows) > 20 else None,
        # New-ticket choices stay active-only. History can include a closed desk,
        # but never staff routing fields or unrelated inactive department names.
        "departments": [{"id": desk.id, "title": desk.title} for desk in desks],
        "filter_departments": [{"id": desk.id, "title": desk.title} for desk in history_desks],
    }


class TicketBody(BaseModel):
    model_config = ConfigDict(extra="forbid", str_strip_whitespace=True)
    subject: str = Field(min_length=1, max_length=128)
    text: str = Field(min_length=1, max_length=4000)
    department_id: int | None = Field(None, ge=1, strict=True)
    service_id: int | None = Field(None, ge=1, strict=True)
    request_key: str | None = Field(None, min_length=16, max_length=64, pattern=r"^[A-Za-z0-9_-]+$")


@router.post("/tickets")
async def new_ticket(body: TicketBody, ctx: WebApp) -> dict[str, Any]:
    from paurubot.core import ticket_media

    # Serializes Mini App opens by this customer before checking the open-ticket limit.
    await ctx.session.refresh(ctx.customer, ["id"], with_for_update=True)
    fingerprint = ticket_media.fingerprint(body.model_dump(exclude={"request_key"}))
    if body.request_key:
        previous = await ctx.session.scalar(
            select(Ticket).where(
                Ticket.customer_id == ctx.customer.id,
                Ticket.shop_id == ctx.shop.id,
                Ticket.request_key == body.request_key,
            )
        )
        if previous is not None:
            ticket_media.check_replay(previous.request_hash, fingerprint)
            return {"ticket": _ticket_view(previous)}
    service = await _owned_service(ctx, body.service_id)
    if service is not None and service.shop_id != ctx.shop.id:
        raise HTTPException(status_code=404, detail="service_not_found")
    try:
        await tickets.check_submission(ctx.session, ctx.customer, ctx.cfg, opening=True, text=body.text)
        ticket = await tickets.open_ticket(
            ctx.session,
            ctx.customer,
            body.subject,
            source="webapp",
            department_id=body.department_id,
            open_limit=ctx.cfg.get("ticket_open_limit", 3),
        )
        ticket.request_key, ticket.request_hash = body.request_key, fingerprint
        if service is not None:
            ticket.service_id = service.id
            ticket.service_context = ticket_media.service_context(service)
        message = await tickets.add_message(
            ctx.session, ticket, author_type="customer", author_id=ctx.customer.id, text=body.text
        )
    except tickets.TicketError as exc:
        raise HTTPException(status_code=400, detail=exc.key) from exc
    await queue.enqueue(
        ctx.session,
        "notify",
        "ticket_new_message",
        {"ticket_id": ticket.id, "message_id": message.id},
        shop_id=ctx.shop.id,
    )
    return {"ticket": _ticket_view(ticket)}


@router.get("/tickets/{ticket_id}")
async def ticket_thread(
    ticket_id: int, ctx: WebApp, before: int | None = Query(None, ge=1)
) -> dict[str, Any]:
    ticket = await _own_ticket(ctx, ticket_id)
    stmt = select(TicketMessage).where(
        TicketMessage.ticket_id == ticket.id, TicketMessage.is_internal.is_(False)
    )
    if before is not None:
        stmt = stmt.where(TicketMessage.id < before)
    rows = list(await ctx.session.scalars(stmt.order_by(TicketMessage.id.desc()).limit(101)))
    page = rows[:100]
    return {
        "ticket": _ticket_view(ticket),
        "next_before": page[-1].id if len(rows) > 100 else None,
        "can_reopen": tickets.can_reopen(ticket, ctx.cfg),
        "files_enabled": ctx.cfg.get("ticket_files_enabled", True),
        "file_mb": min(4, int(ctx.cfg.get("ticket_file_mb", 4))),
        "body_max": ctx.cfg.get("ticket_body_max", 3500),
        "messages": [
            {
                "id": row.id,
                "from": "me" if row.author_type == "customer" else "support",
                "text": row.text,
                "has_attachment": bool(row.attachment_file_id or row.attachment_size),
                "attachment_expired": row.attachment_expired,
                "created_at": _iso(row.created_at),
                "reaction": row.reaction if row.author_type == "staff" else None,
            }
            for row in reversed(page)
        ],
    }


class TicketReplyBody(BaseModel):
    model_config = ConfigDict(extra="forbid", str_strip_whitespace=True)
    text: str = Field(min_length=1, max_length=4000)
    request_key: str | None = Field(None, min_length=16, max_length=64, pattern=r"^[A-Za-z0-9_-]+$")


@router.post("/tickets/{ticket_id}/reply")
async def ticket_answer(ticket_id: int, body: TicketReplyBody, ctx: WebApp) -> dict[str, Any]:
    from paurubot.core import ticket_media

    await ctx.session.refresh(ctx.customer, ["id"], with_for_update=True)
    ticket = await _own_ticket(ctx, ticket_id, lock=True)
    fingerprint = ticket_media.fingerprint({"text": body.text})
    if await ticket_media.replayed(ctx.session, ticket, ctx.customer.id, body.request_key, fingerprint):
        return {"ticket": _ticket_view(ticket)}
    try:
        await tickets.check_submission(ctx.session, ctx.customer, ctx.cfg, text=body.text)
        await tickets.prepare_reply(ctx.session, ticket, ctx.cfg)
        message = await tickets.add_message(
            ctx.session, ticket, author_type="customer", author_id=ctx.customer.id, text=body.text
        )
    except tickets.TicketError as exc:
        raise HTTPException(status_code=409, detail=exc.key) from exc
    message.request_key, message.request_hash = body.request_key, fingerprint
    await queue.enqueue(
        ctx.session,
        "notify",
        "ticket_new_message",
        {"ticket_id": ticket.id, "message_id": message.id},
        shop_id=ctx.shop.id,
    )
    return {"ticket": _ticket_view(ticket)}


class ReactionBody(BaseModel):
    model_config = ConfigDict(extra="forbid")
    reaction: Literal["up", "down"] | None


@router.put("/tickets/{ticket_id}/messages/{message_id}/reaction")
async def react(ticket_id: int, message_id: int, body: ReactionBody, ctx: WebApp) -> dict[str, Any]:
    """The customer rates a support reply, or takes the rating back (F-22)."""
    ticket = await _own_ticket(ctx, ticket_id)
    message = await ctx.session.get(TicketMessage, message_id)
    if (
        message is None
        or message.ticket_id != ticket.id
        or message.is_internal
        or message.author_type != "staff"
    ):
        raise HTTPException(status_code=404, detail="message_not_found")
    message.reaction = body.reaction
    await ctx.session.commit()
    return {"id": message.id, "reaction": message.reaction}


@router.post("/tickets/{ticket_id}/close")
async def ticket_close(ticket_id: int, ctx: WebApp) -> dict[str, Any]:
    ticket = await _own_ticket(ctx, ticket_id, lock=True)
    await tickets.close(ctx.session, ticket)
    return {"ticket": _ticket_view(ticket)}


# --- the reseller's desk in the Mini App (TEN-15) ----------------------------------------


def _reseller(ctx: WebApp) -> None:
    profile = ctx.customer.reseller_profile
    if profile is None or not profile.is_current:
        raise HTTPException(status_code=403, detail="not_reseller")


@router.get("/reseller/desk")
async def reseller_desk_view(ctx: WebApp, days: int = Query(3, ge=1, le=60)) -> dict[str, Any]:
    _reseller(ctx)
    figures = await reseller_desk.figures(ctx.session, ctx.customer, days)
    return {
        "figures": {
            "active": figures.active,
            "expiring": figures.expiring,
            "month_orders": figures.month_orders,
            "month_amount": figures.month_amount,
        },
        "expiring": await reseller_desk.expiring_rows(ctx.session, ctx.customer, days),
    }


class RenewManyBody(BaseModel):
    service_ids: list[int] = Field(min_length=1, max_length=reseller_desk.RENEW_LIMIT)


@router.post("/reseller/renew")
async def reseller_renew(body: RenewManyBody, ctx: WebApp) -> dict[str, Any]:
    _reseller(ctx)
    services = await reseller_desk.owned_services(ctx.session, ctx.customer, body.service_ids)
    result = await reseller_desk.renew_many(ctx.session, ctx.customer, services)
    return {
        "renewed": [s.id for s in result.renewed],
        "failed": [{"id": s.id, "error": key} for s, key in result.failed],
        "balance": await wallet_balance(ctx.session, ctx.shop.id, ctx.customer.id),
    }


# --- lucky wheel & lotteries in the Mini App -------------------------------------------


@router.get("/wheel")
async def wheel_info(ctx: WebApp) -> dict[str, Any]:
    from paurubot.core import growth

    cfg = ctx.cfg
    enabled = bool(cfg.get("wheel_enabled"))
    style = str(cfg.get("wheel_style") or "wheel")
    next_at = await growth.next_spin_at(ctx.session, ctx.customer, cfg) if enabled else None
    last = await growth.last_spin(ctx.session, ctx.customer)
    can_spin = False
    reason: str | None = None
    if enabled:
        try:
            await growth._check_spin(ctx.session, ctx.customer, cfg, lock=False)
            can_spin = True
        except growth.GrowthError as exc:
            reason = exc.key
    return {
        "enabled": enabled,
        "style": style,
        "buyers_only": bool(cfg.get("wheel_buyers_only")),
        "min_balance": int(cfg.get("wheel_min_balance") or 0),
        "cooldown_hours": int(cfg.get("wheel_every_hours") or 24),
        "can_spin": can_spin,
        "reason": reason,
        "next_spin_at": next_at.isoformat() if next_at else None,
        "bonus_spins": ctx.customer.bonus_spins if style == "wheel" else 0,
        "prizes": list(cfg.get("wheel_prizes") or []) if style == "wheel" else [],
        "dice_prize_amount": int(cfg.get("wheel_dice_prize") or 0) if style in ("dice", "slot") else 0,
        "last_spin": (
            {
                "label": last.label,
                "kind": last.kind,
                "value": last.value,
                "at": last.created_at.isoformat(),
            }
            if last is not None
            else None
        ),
    }


@router.post("/wheel/spin")
async def wheel_spin(ctx: WebApp) -> dict[str, Any]:
    import secrets as _secrets

    from paurubot.core import growth

    cfg = ctx.cfg
    style = str(cfg.get("wheel_style") or "wheel")
    rolled: int | None = None
    try:
        if style in ("dice", "slot"):
            hi = 6 if style == "dice" else 64

            async def _web_roll() -> int:
                nonlocal rolled
                rolled = _secrets.SystemRandom().randint(1, hi)
                return rolled

            outcome = await growth.dice_spin(ctx.session, ctx.customer, cfg, roll=_web_roll)
        else:
            outcome = await growth.spin(ctx.session, ctx.customer, cfg)
    except growth.GrowthError as exc:
        raise HTTPException(status_code=409, detail=exc.key) from exc
    await ctx.session.commit()
    next_at = await growth.next_spin_at(ctx.session, ctx.customer, cfg)
    return {
        "index": outcome.index,
        "prize": outcome.prize,
        "code": outcome.code,
        "rolled": rolled,
        "won": outcome.prize.get("kind") not in {"none", "nothing"},
        "spin_id": outcome.spin_id,
        "balance": await wallet_balance(ctx.session, ctx.shop.id, ctx.customer.id),
        "next_spin_at": next_at.isoformat() if next_at else None,
        "bonus_spins": ctx.customer.bonus_spins if style == "wheel" else 0,
    }


@router.get("/lottery")
async def lottery_info(ctx: WebApp) -> dict[str, Any]:
    from paurubot.core import growth
    from paurubot.db.models import LotteryEntry

    lot = await growth.open_lottery(ctx.session, ctx.shop.id)
    if lot is None:
        return {"lottery": None}
    joined = (
        await ctx.session.scalar(
            select(LotteryEntry.id).where(
                LotteryEntry.lottery_id == lot.id, LotteryEntry.customer_id == ctx.customer.id
            )
        )
        is not None
    )
    board = await growth.standings(ctx.session, lot)
    my_rank: int | None = None
    my_points = 0
    for idx, entry in enumerate(board, start=1):
        if entry.customer_id == ctx.customer.id:
            my_rank = idx
            my_points = entry.points
            break
    top_ids = [e.customer_id for e in board[:10]]
    people = (
        {c.id: c for c in await ctx.session.scalars(select(Customer).where(Customer.id.in_(top_ids)))}
        if top_ids
        else {}
    )
    top = []
    for idx, entry in enumerate(board[:10], start=1):
        person = people.get(entry.customer_id)
        top.append(
            {
                "rank": idx,
                "name": growth.masked(person.display_name if person else None),
                "points": entry.points,
                "is_me": entry.customer_id == ctx.customer.id,
            }
        )
    return {
        "lottery": {
            "id": lot.id,
            "title": lot.title,
            "mode": lot.mode,
            "prize": lot.prize,
            "prizes": growth.prize_list(lot),
            "points_per": lot.points_per,
            "ends_at": lot.ends_at.isoformat(),
            "joined": joined,
            "my_points": my_points,
            "my_rank": my_rank,
            "entrants": len(board),
            "total_tickets": sum(e.points for e in board),
            "board": top,
        }
    }


@router.post("/lottery/join")
async def lottery_join(ctx: WebApp) -> dict[str, Any]:
    from paurubot.core import growth

    lot = await growth.open_lottery(ctx.session, ctx.shop.id)
    if lot is None:
        raise HTTPException(status_code=404, detail="lottery_none")
    try:
        added = await growth.join(ctx.session, lot, ctx.customer)
    except growth.GrowthError as exc:
        raise HTTPException(status_code=409, detail=exc.key) from exc
    await ctx.session.commit()
    return {"ok": True, "joined": True, "already_joined": not added}


router.include_router(webapp_auto_renew.router)


router.include_router(webapp_ticket_media.router)


# --- Two-Step Approval-First Partner Application (v0.1.3) -----------------------------------
# Step 1: Customer applies WITHOUT sending a bot token.
# Step 2: ONLY after parent approves (`status == "approved"`), customer submits bot token & title.


class PartnerApplyBody(BaseModel):
    contact_info: str = Field(min_length=2, max_length=160)
    channel_or_brand: str = Field(min_length=2, max_length=160)
    expected_monthly_sales: str = Field(min_length=1, max_length=96)
    note: str = Field(default="", max_length=2000)


class PartnerCompleteBody(BaseModel):
    token: str = Field(min_length=20, max_length=128)
    title: str = Field(default="", max_length=96)
    install_id: str | None = Field(default=None, max_length=64)


async def _partner_program_enabled(ctx: Any) -> bool:
    from paurubot.core import settings as shop_settings

    cfg = await shop_settings.load(ctx.session, ctx.shop.id)
    return bool(cfg.get("partner_program_enabled", True))


@router.get("/partner-apply")
async def get_partner_application(ctx: WebApp) -> dict[str, Any]:
    from paurubot.db.models.partner import PartnerApplication

    if ctx.shop.parent_id is not None:
        raise HTTPException(status_code=403, detail="main_shop_only")
    if not await _partner_program_enabled(ctx):
        raise HTTPException(status_code=403, detail="partner_program_disabled")
    app = await ctx.session.scalar(
        select(PartnerApplication)
        .where(
            PartnerApplication.parent_shop_id == ctx.shop.id,
            PartnerApplication.customer_id == ctx.customer.id,
        )
        .order_by(PartnerApplication.id.desc())
        .limit(1)
    )
    if app is None:
        return {"application": None}
    bot_username = bot_title = None
    if app.created_shop_id is not None:
        from paurubot.db.models import Shop

        shop = await ctx.session.get(Shop, app.created_shop_id)
        if shop is not None:
            bot_username, bot_title = shop.bot_username, shop.title
    return {
        "application": {
            "id": app.id,
            "status": app.status,
            "can_submit_token": app.status == "approved",
            "contact_info": app.contact_info,
            "channel_or_brand": app.channel_or_brand,
            "expected_monthly_sales": app.expected_monthly_sales,
            "admin_note": app.admin_note,
            "created_shop_id": app.created_shop_id,
            "bot_username": bot_username,
            "bot_title": bot_title,
            "created_at": app.created_at.isoformat(),
        }
    }


@router.post("/partner-apply", status_code=201)
async def submit_partner_application_route(body: PartnerApplyBody, ctx: WebApp) -> dict[str, Any]:
    from paurubot.core import partner_network as pn

    if ctx.shop.parent_id is not None:
        raise HTTPException(status_code=403, detail="main_shop_only")
    if not await _partner_program_enabled(ctx):
        raise HTTPException(status_code=403, detail="partner_program_disabled")
    try:
        app = await pn.submit_partner_application(
            ctx.session,
            parent_shop_id=ctx.shop.id,
            customer_id=ctx.customer.id,
            contact_info=body.contact_info,
            channel_or_brand=body.channel_or_brand,
            expected_monthly_sales=body.expected_monthly_sales,
            note=body.note,
        )
    except pn.NetworkError as exc:
        raise HTTPException(status_code=409, detail=exc.key) from None
    await ctx.session.commit()
    return {"id": app.id, "status": app.status, "can_submit_token": False}


@router.post("/partner-apply/complete")
async def complete_partner_application_route(body: PartnerCompleteBody, ctx: WebApp) -> dict[str, Any]:
    """Unlockable ONLY when parent has approved the customer's application (`status == 'approved'`)."""
    from paurubot.core import partner_bots as pb
    from paurubot.core import partner_network as pn
    from paurubot.db.models.partner import PartnerApplication

    if ctx.shop.parent_id is not None:
        raise HTTPException(status_code=403, detail="main_shop_only")
    if not await _partner_program_enabled(ctx):
        raise HTTPException(status_code=403, detail="partner_program_disabled")
    app = await ctx.session.scalar(
        select(PartnerApplication)
        .where(
            PartnerApplication.parent_shop_id == ctx.shop.id,
            PartnerApplication.customer_id == ctx.customer.id,
            PartnerApplication.status == "approved",
        )
        .order_by(PartnerApplication.id.desc())
        .limit(1)
    )
    if app is None:
        raise HTTPException(status_code=403, detail="application_not_approved")
    install = body.install_id
    if install:
        await install_progress.start(install, owner=f"customer:{ctx.customer.id}")

    async def on_step(key: str, state: str = "done") -> None:
        await install_progress.step(install, key, state)

    try:
        shop, _cfg, report = await pn.complete_partner_application(
            ctx.session, app, token=body.token, title=body.title, on_step=on_step
        )
    except (pn.NetworkError, pb.PartnerBotError) as exc:
        await install_progress.fail(install, exc.key)
        raise HTTPException(status_code=422, detail=exc.key) from None
    except Exception:
        await install_progress.fail(install, "install_failed")
        raise
    await ctx.session.commit()
    from paurubot.core import resale

    await install_progress.step(install, "webhook", "running")
    try:
        await resale.point_webhook(shop.id)
    except Exception:
        pass
    await install_progress.step(install, "webhook")
    await install_progress.finish(install, shop_id=shop.id, bot_username=shop.bot_username)
    return {
        "ok": True,
        "shop_id": shop.id,
        "bot_username": shop.bot_username,
        "title": shop.title,
        **report,
    }


@router.get("/partner-install/{install_id}")
async def partner_install_status(install_id: str, ctx: WebApp) -> dict[str, Any]:
    """Live progress of the bot this customer is creating; polled while the request runs."""
    data = await install_progress.get(install_id)
    if data is None or data.get("owner") != f"customer:{ctx.customer.id}":
        raise HTTPException(status_code=404, detail="install_not_found")
    return data


class WheelClaimBody(BaseModel):
    spin_id: int = Field(gt=0, le=2147483647)
    service_id: int = Field(gt=0, le=2147483647)


@router.post("/wheel/claim")
async def wheel_claim(ctx: WebApp, body: WheelClaimBody) -> dict[str, int]:
    from paurubot.core import wheel_delivery

    order = await wheel_delivery.claim(ctx.session, ctx.customer, body.spin_id, body.service_id)
    if order is None:
        raise HTTPException(status_code=409, detail="wheel_unavailable")
    await ctx.session.commit()
    return {"order_id": order.id}


@router.get("/wheel/targets")
async def wheel_targets(
    ctx: WebApp, spin_id: int = Query(gt=0, le=2147483647), after: int = Query(0, ge=0, le=2147483647)
) -> dict[str, Any]:
    from paurubot.core import wheel_delivery

    ids = await wheel_delivery.targets(ctx.session, ctx.customer, spin_id, after)
    return {"ids": ids[:10], "more": len(ids) > 10}
