"""Store the award with the order so retries always use the checkout price."""

import secrets

from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.config import get_settings
from paurubot.core import settings
from paurubot.db.base import utcnow
from paurubot.db.models import Customer, Order, OrderKind, Shop

PREFIX = "catalog_discount_draw_"


def draw(seed: int, low: int, high: int) -> int:
    return low + seed * (high - low + 1) // 10**12 if high > 0 and high >= low else 0


async def apply(db: AsyncSession, c: Customer, o: Order) -> None:
    if (
        o.source != "bot"
        or o.kind != OrderKind.PURCHASE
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
    # Serialize concurrent quotes before reading earlier draws and reservations.
    shop = await db.scalar(select(Shop).where(Shop.id == c.shop_id).with_for_update())
    if not shop or shop.reseller_profile_id or shop.own_account_id:
        return
    month = utcnow().astimezone(get_settings().tz).strftime("%Y-%m")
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
    rule = max(choices, key=lambda k: choices[k])
    amount = choices[rule]
    o.params = {**o.params, "draw_seed": {"month": month, "seed": seed}}
    if not amount:
        return
    o.params = {**o.params, "surprise": {"month": month, "rule": rule, "amount": amount}}
    o.amount -= amount
    o.code_discount = amount
