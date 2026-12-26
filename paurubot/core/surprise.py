"""Store the award with the order so retries always use the checkout price."""

import secrets
from typing import Any

from sqlalchemy import func, or_, select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.config import get_settings
from paurubot.core import settings
from paurubot.db.base import utcnow
from paurubot.db.models import Customer, Order, OrderKind, OrderStatus, Shop

PREFIX = "catalog_discount_draw_"


def draw(seed: int, low: int, high: int) -> int:
    return low + seed * (high - low + 1) // 10**12 if high > 0 and high >= low else 0


async def apply(db: AsyncSession, c: Customer, o: Order) -> None:
    if (
        o.source not in ("bot", "webapp")
        or o.kind not in (OrderKind.PURCHASE, OrderKind.RENEW)
        or not o.plan_id
        or c.is_reseller
        or c.is_banned
        or o.discount_code_id
        or o.reseller_discount
        or o.amount < 2
    ):
        return
    cfg = await settings.load(db, c.shop_id)
    if not cfg.get("discounts_enabled", True) or not (
        cfg.get(PREFIX + "high") or cfg.get(PREFIX + "max_pct")
    ):
        return
    if o.kind == OrderKind.RENEW and not cfg[PREFIX + "renew"]:
        return
    if o.amount < cfg[PREFIX + "minimum"]:
        return
    if cfg[PREFIX + "plans"] and o.plan_id not in cfg[PREFIX + "plans"]:
        return
    # Serialize concurrent quotes before reading earlier draws and reservations.
    shop = await db.scalar(select(Shop).where(Shop.id == c.shop_id).with_for_update())
    if not shop or shop.reseller_profile_id or shop.own_account_id:
        return
    month = utcnow().astimezone(get_settings().tz).strftime("%Y-%m")
    limit = cfg[PREFIX + "quota"]
    if limit:
        count = await db.scalar(
            select(func.count(Order.id)).where(*active(c.shop_id, month), Order.customer_id == c.id)
        )
        if (count or 0) >= limit:
            return
    data = Order.params["draw_seed"]
    prior = await db.scalar(
        select(Order.params)
        .where(
            Order.shop_id == c.shop_id,
            Order.customer_id == c.id,
            Order.plan_id == o.plan_id,
            data["month"].as_string() == month,
        )
        .order_by(Order.id)
        .limit(1)
    )
    seed = prior["draw_seed"]["seed"] if prior else secrets.randbelow(10**12)
    fixed = draw(seed, cfg[PREFIX + "low"], cfg[PREFIX + "high"])
    rate = draw(seed, cfg[PREFIX + "min_pct"], cfg[PREFIX + "max_pct"])
    choices = {"fixed": fixed if fixed < o.amount else 0, "percent": o.amount * rate // 100}
    for name, value in choices.items():
        cap = cfg[PREFIX + name + "_budget"]
        if cap and value:
            used = await db.scalar(
                select(func.sum(Order.code_discount)).where(
                    *active(c.shop_id, month), Order.params["surprise"]["rule"].as_string() == name
                )
            )
            if (used or 0) + value > cap:
                choices[name] = 0
    rule = max(choices, key=lambda k: choices[k])
    amount = choices[rule]
    o.params = {**o.params, "draw_seed": {"month": month, "seed": seed}}
    if not amount:
        return
    o.params = {**o.params, "surprise": {"month": month, "rule": rule, "amount": amount}}
    o.amount -= amount
    o.code_discount = amount


def active(shop_id: int, month: str) -> tuple[Any, ...]:
    # Do not release awaiting payments. The provider can still confirm them.
    return (
        Order.shop_id == shop_id,
        Order.params["surprise"]["month"].as_string() == month,
        Order.status.not_in([OrderStatus.CANCELED, OrderStatus.FAILED, OrderStatus.REFUNDED]),
        or_(Order.status != OrderStatus.PENDING, Order.expires_at.is_(None), Order.expires_at > utcnow()),
    )


def current_month() -> str:
    return utcnow().astimezone(get_settings().tz).strftime("%Y-%m")


async def ledger(db: AsyncSession, shop_id: int, before: int = 0) -> list[Order]:
    # Use the order as the unique journal entry. Its status tracks refunds and cancellations.
    query = select(Order).where(
        Order.shop_id == shop_id, Order.params["surprise"]["rule"].as_string().in_(["fixed", "percent"])
    )
    if before:
        query = query.where(Order.id < before)
    return list(await db.scalars(query.order_by(Order.id.desc()).limit(11)))


async def summary(db: AsyncSession, shop_id: int, month: str) -> list[tuple[str, bool, int, int]]:
    rows = await db.execute(
        select(
            Order.params["surprise"]["rule"].as_string().label("rule_name"),
            Order.status,
            func.count(Order.id),
            func.sum(Order.code_discount),
        )
        .where(*active(shop_id, month))
        .group_by("rule_name", Order.status)
    )
    totals: dict[tuple[str, bool], tuple[int, int]] = {}
    for rule, status, count, amount in rows:
        key = (rule, status in (OrderStatus.PENDING, OrderStatus.AWAITING_PAYMENT))
        n, old = totals.get(key, (0, 0))
        totals[key] = (n + count, old + amount)
    return [(k, r, n, a) for (k, r), (n, a) in sorted(totals.items())]
