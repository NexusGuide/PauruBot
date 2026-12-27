import secrets
from datetime import timedelta

from sqlalchemy import func, select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.config import get_settings
from paurubot.core import settings
from paurubot.db.base import utcnow
from paurubot.db.models import (
    Customer,
    Order,
    OrderKind,
    OrderStatus,
    PanelKind,
    Service,
    ServiceStatus,
    Shop,
    ShopStatus,
)
from paurubot.ledger import wallet
from paurubot.ledger.posting import InsufficientFunds
from paurubot.worker import queue


async def claim(
    db: AsyncSession,
    shop_id: int,
    cid: int,
    sid: int,
    *,
    confirmed: int = 0,
    automatic: bool = False,
    receipt: list[str] | None = None,
) -> Order | None:
    cfg = await settings.load(db, shop_id)
    if not cfg.get("emergency_enabled"):
        return None
    if automatic and not cfg.get("emergency_auto"):
        return None
    s = await db.scalar(
        select(Service)
        .where(Service.id == sid, Service.customer_id == cid, Service.shop_id == shop_id)
        .with_for_update()
        .execution_options(populate_existing=True)
    )
    if (
        not s
        or s.is_trial
        or s.disabled_reason
        or s.status not in {ServiceStatus.EXPIRED, ServiceStatus.LIMITED}
    ):
        return None
    if (
        not s.panel
        or s.panel.shop_id != shop_id
        or s.panel.national_mode
        or not s.panel.is_active
        or s.panel.kind
        not in (PanelKind.MARZBAN, PanelKind.PASARGUARD, PanelKind.MARZNESHIN, PanelKind.REMNAWAVE)
        or (s.panel.kind == PanelKind.MARZNESHIN and not (s.panel.options or {}).get("service_ids"))
        or (s.panel.kind == PanelKind.REMNAWAVE and not (s.panel.options or {}).get("squad_ids"))
    ):
        return None
    # Serialize eligibility checks and daily allocation across customers of this shop.
    shop = await db.scalar(
        select(Shop).where(Shop.id == shop_id).with_for_update().execution_options(populate_existing=True)
    )
    if not shop or shop.status != ShopStatus.ACTIVE or shop.reseller_profile_id or shop.own_account_id:
        return None
    if not await db.scalar(
        select(Customer.id).where(
            Customer.id == cid, Customer.shop_id == shop_id, Customer.is_banned.is_(False)
        )
    ):
        return None
    if not cfg["emergency_on_limit" if s.status == ServiceStatus.LIMITED else "emergency_on_expiry"]:
        return None
    if cfg["emergency_plans"] and s.plan_id not in cfg["emergency_plans"]:
        return None
    purchase = await db.scalar(
        select(Order.id)
        .where(
            Order.shop_id == shop_id,
            Order.customer_id == cid,
            Order.service_id == sid,
            Order.kind.in_([OrderKind.PURCHASE, OrderKind.RENEW]),
            Order.status == OrderStatus.COMPLETED,
            Order.amount > 0,
            Order.amount >= cfg["emergency_minimum"],
            Order.source != "emergency",
        )
        .order_by(Order.id.desc())
        .limit(1)
    )
    if (s.pause_state or {}).get("until"):
        return None
    if not purchase:
        return None
    now = utcnow()
    existing = select(Order.id).where(
        Order.shop_id == shop_id,
        Order.source == "emergency",
        Order.status.not_in([OrderStatus.FAILED, OrderStatus.REFUNDED, OrderStatus.CANCELED]),
    )
    if await db.scalar(
        existing.where(
            Order.customer_id == cid,
            (Order.paid_at >= now - timedelta(days=cfg["emergency_cooldown"]))
            | (Order.params["origin_order"].as_integer() == purchase),
        ).limit(1)
    ):
        return None
    cap = cfg["emergency_daily"]
    if cap:
        midnight = now.astimezone(get_settings().tz).replace(hour=0, minute=0, second=0, microsecond=0)
        count = await db.scalar(
            select(func.count()).select_from(existing.where(Order.paid_at >= midnight).subquery())
        )
        if (count or 0) >= cap:
            return None
    params = {
        "custom": {"gb": cfg["emergency_gb"], "days": 1},
        "hours": cfg["emergency_hours"],
        "panel_id": s.panel_id,
        "origin_order": purchase,
        "origin_service": sid,
        "label": "emergency",
    }
    price = cfg["emergency_price"]
    if automatic and price:
        permit = (s.alerts_sent or {}).get("emergency_consent")
        if permit != [cid, s.panel_id, s.plan_id, price, cfg["emergency_gb"], cfg["emergency_hours"]]:
            return None
        confirmed = price
    if price != confirmed:
        return None
    if cfg.get("emergency_review"):
        if automatic:
            return None
        snapshot = [cid, purchase, s.panel_id, s.plan_id, price, cfg["emergency_gb"], cfg["emergency_hours"]]
        review = s.emergency_review or {}
        if review.get("snapshot") != snapshot or review.get("until", 0) <= int(now.timestamp()):
            review = {
                "snapshot": snapshot,
                "token": secrets.token_hex(6),
                "state": "pending",
                "until": int(now.timestamp()) + cfg["emergency_ttl"] * 3600,
            }
            s.emergency_review = review
            await db.flush()
        if review["state"] != "approved":
            if receipt is not None and review["state"] == "pending":
                receipt.append(review["token"])
            return None
    order = Order(
        amount=price,
        base_price=price,
        shop_id=shop_id,
        customer_id=cid,
        kind=OrderKind.PURCHASE,
        status=OrderStatus.PAID,
        params=params,
        paid_at=now,
        source="emergency",
    )
    try:
        async with db.begin_nested():
            db.add(order)
            await db.flush()
            if price:
                await wallet.charge(db, shop_id, cid, price, order_id=order.id)
    except InsufficientFunds:
        return None
    s.alerts_sent = {k: v for k, v in (s.alerts_sent or {}).items() if k != "emergency_consent"}
    s.emergency_review = None
    await queue.enqueue(
        db,
        "provision",
        "order",
        {"order_id": order.id},
        shop_id=shop_id,
        dedupe_key=f"order:{order.id}:provision",
    )
    return order


async def approve(db: AsyncSession, shop_id: int, sid: int, token: str, *, rejection: str = "") -> bool:
    s = await db.scalar(
        select(Service)
        .where(Service.id == sid, Service.shop_id == shop_id)
        .with_for_update()
        .execution_options(populate_existing=True)
    )
    if not s:
        return False
    r = s.emergency_review or {}
    if (
        r.get("state") != "pending"
        or r["snapshot"][0] != s.customer_id
        or r["token"] != token
        or r["until"] <= int(utcnow().timestamp())
    ):
        return False
    s.emergency_review = {**r, "state": "declined" if rejection else "approved", "reason": rejection}
    await db.flush()
    return True


async def cancel(db: AsyncSession, c: Customer, sid: int, token: str) -> bool:
    s = await db.scalar(
        select(Service)
        .where(Service.id == sid, Service.shop_id == c.shop_id, Service.customer_id == c.id)
        .with_for_update()
        .execution_options(populate_existing=True)
    )
    if not s:
        return False
    r = s.emergency_review or {}
    if (
        r.get("state") not in ("pending", "approved")
        or r["snapshot"][0] != c.id
        or r["token"] != token
        or r["until"] <= int(utcnow().timestamp())
    ):
        return False
    s.emergency_review = None
    await db.flush()
    return True


async def uncertain(db: AsyncSession, shop_id: int, after: int = 0) -> list[Order]:
    return list(
        await db.scalars(
            select(Order)
            .where(
                Order.shop_id == shop_id,
                Order.source == "emergency",
                Order.kind == OrderKind.PURCHASE,
                Order.status == OrderStatus.PROVISIONING,
                Order.params["create"]["parked"].as_boolean().is_(True),
                Order.id > after,
            )
            .order_by(Order.id)
            .limit(11)
        )
    )


async def today(db: AsyncSession, shop_id: int) -> list[tuple[str, int, int]]:
    midnight = utcnow().astimezone(get_settings().tz).replace(hour=0, minute=0, second=0, microsecond=0)
    rows = await db.execute(
        select(Order.status, func.count(Order.id), func.sum(Order.amount))
        .where(Order.shop_id == shop_id, Order.source == "emergency", Order.paid_at >= midnight)
        .group_by(Order.status)
        .order_by(Order.status)
    )
    return [(status.value, int(count), int(amount or 0)) for status, count, amount in rows]


async def consent(db: AsyncSession, c: Customer, sid: int, terms: list[int]) -> bool:
    s = await db.scalar(
        select(Service)
        .where(Service.id == sid, Service.shop_id == c.shop_id, Service.customer_id == c.id)
        .with_for_update()
        .execution_options(populate_existing=True)
    )
    if not s:
        return False
    sent = dict(s.alerts_sent or {})
    if not terms:
        sent.pop("emergency_consent", None)
    else:
        cfg = await settings.load(db, c.shop_id, fresh=True)
        if (
            s.status != ServiceStatus.ACTIVE
            or s.is_trial
            or not cfg["emergency_enabled"]
            or not cfg["emergency_auto"]
            or cfg["emergency_review"]
            or not cfg["emergency_price"]
            or terms != [cfg["emergency_price"], cfg["emergency_gb"], cfg["emergency_hours"]]
        ):
            return False
        sent["emergency_consent"] = [c.id, s.panel_id, s.plan_id, *terms]
    s.alerts_sent = sent
    await db.flush()
    return True
