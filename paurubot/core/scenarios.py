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


async def change(db: AsyncSession, shop: int, who: Actor, minutes: int, values: dict[str, bool]) -> bool:
    if (
        not values
        or not set(values) <= OPTIONS
        or not 1 <= minutes <= 10080
        or not all(type(v) is bool for v in values.values())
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
    until = int((utcnow() + timedelta(minutes=minutes)).timestamp())
    await settings.set_many(db, shop, values)
    db.add(ShopSetting(shop_id=shop, key=KEY, value={"until": until, "previous": saved, "temporary": values}))
    await record(
        db,
        shop_id=shop,
        actor=who,
        action="scenario.apply",
        entity="shop",
        entity_id=shop,
        after={"until": until, "values": values},
    )
    return True


async def restore(db: AsyncSession, shop: int, who: Actor, *, due: bool = False) -> dict[str, Any] | None:
    await lock_shop(db, shop)
    row = await db.get(ShopSetting, (shop, KEY), populate_existing=True, with_for_update=True)
    if not row or (due and row.value["until"] > utcnow().timestamp()):
        return None
    temp = row.value["temporary"]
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
