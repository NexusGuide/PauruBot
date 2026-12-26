"""One temporary switch set per shop. Later manual edits take precedence."""

from datetime import timedelta
from typing import Any

from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.audit.log import Actor, record
from paurubot.core import settings
from paurubot.core.shops import lock_shop
from paurubot.db.base import utcnow
from paurubot.db.models import ShopSetting

KEY = "temporary_switches"
OPTIONS = {"trial_enabled", "lottery_enabled", "wheel_enabled", "move_enabled", "custom_buy_enabled"}


async def change(
    db: AsyncSession,
    shop: int,
    who: Actor,
    minutes: int,
    values: dict[str, bool],
    durations: dict[str, int] | None = None,
) -> bool:
    if (
        not values
        or not set(values) <= OPTIONS
        or not 1 <= minutes <= 10080
        or not all(type(v) is bool for v in values.values())
    ):
        raise ValueError
    durations = durations or {}
    if not set(durations) <= set(values) or any(
        type(m) is not int or not 1 <= m <= 10080 for m in durations.values()
    ):
        raise ValueError
    await lock_shop(db, shop)
    if await db.get(ShopSetting, (shop, KEY)):
        return False
    await db.execute(
        select(ShopSetting.key)
        .where(ShopSetting.shop_id == shop, ShopSetting.key.in_(values.keys()))
        .with_for_update()
    )
    cfg = await settings.load(db, shop, fresh=True)
    saved = {k: cfg[k] for k in values}
    now = utcnow()
    deadlines = {k: int((now + timedelta(minutes=durations.get(k, minutes))).timestamp()) for k in values}
    until = min(deadlines.values())
    await settings.set_many(db, shop, values)
    db.add(
        ShopSetting(
            shop_id=shop,
            key=KEY,
            value={"until": until, "deadlines": deadlines, "previous": saved, "temporary": values},
        )
    )
    await record(
        db,
        shop_id=shop,
        actor=who,
        action="scenario.apply",
        entity="shop",
        entity_id=shop,
        after={"until": until, "deadlines": deadlines, "values": values},
    )
    return True


async def restore(db: AsyncSession, shop: int, who: Actor, *, due: bool = False) -> dict[str, Any] | None:
    await lock_shop(db, shop)
    row = await db.get(ShopSetting, (shop, KEY), populate_existing=True, with_for_update=True)
    if not row or (due and row.value["until"] > utcnow().timestamp()):
        return None
    all_values = row.value["temporary"]
    deadlines = row.value.get("deadlines") or dict.fromkeys(all_values, row.value["until"])
    now = utcnow().timestamp()
    temp = {k: v for k, v in all_values.items() if not due or deadlines[k] <= now}
    current = dict(
        (
            await db.execute(
                select(ShopSetting.key, ShopSetting.value)
                .where(ShopSetting.shop_id == shop, ShopSetting.key.in_(temp.keys()))
                .with_for_update()
            )
        ).all()
    )
    old = {k: row.value["previous"][k] for k in temp if k in OPTIONS and current.get(k) == temp[k]}
    if old:
        await settings.set_many(db, shop, old)
    remaining = {k: v for k, v in all_values.items() if k not in temp}
    if remaining:
        row.value = {
            "until": min(deadlines[k] for k in remaining),
            "deadlines": {k: deadlines[k] for k in remaining},
            "temporary": remaining,
            "previous": {k: row.value["previous"][k] for k in remaining},
        }
    else:
        await db.delete(row)
    await record(
        db,
        shop_id=shop,
        actor=who,
        action="scenario.restore",
        entity="shop",
        entity_id=shop,
        after={"restored": old},
    )
    return old
