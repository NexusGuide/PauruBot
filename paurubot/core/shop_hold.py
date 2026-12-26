"""Owner-initiated holds on a direct child shop, isolated from disconnect actions."""

from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.audit.log import Actor, record
from paurubot.db.models import Service, ServiceStatus, Shop, ShopSetting, ShopStatus
from paurubot.worker import queue

KEY = "operator_hold"


async def change(
    session: AsyncSession, parent: int, target: int, hold: bool, reason: str, actor: Actor
) -> int | None:
    if not reason.strip() or len(reason) > 240:
        return None
    shop = await session.scalar(
        select(Shop)
        .where(Shop.id == target, Shop.parent_id == parent)
        .with_for_update()
        .execution_options(populate_existing=True)
    )
    if not shop:
        return None
    flag = await session.get(ShopSetting, (target, KEY))
    if hold:
        if flag or shop.status != ShopStatus.ACTIVE:
            return None
        session.add(ShopSetting(shop_id=target, key=KEY, value={"bot": shop.bot_user_id}))
        shop.status = ShopStatus.SUSPENDED
    else:
        if not flag or shop.status != ShopStatus.SUSPENDED or flag.value["bot"] != shop.bot_user_id:
            return None
        await session.delete(flag)
        shop.status = ShopStatus.ACTIVE
    audit = await record(
        session,
        shop_id=parent,
        actor=actor,
        action="shop.hold" if hold else "shop.release",
        entity="shop",
        entity_id=target,
        after={"reason": reason},
    )
    rows = await session.execute(
        select(Service.id, Service.customer_id).where(
            Service.shop_id == target, Service.status != ServiceStatus.DELETED
        )
    )
    count = 0
    for sid, cid in rows:
        await queue.enqueue(
            session,
            "bulk",
            "service",
            {
                "service_id": sid,
                "owner": cid,
                "reason": "shop_hold",
                "action": "disable" if hold else "enable",
            },
            shop_id=target,
            dedupe_key=f"shop-hold:{audit.id}:{sid}",
        )
        count += 1
    return count


async def held(session: AsyncSession, shop_id: int) -> bool:
    return bool(
        await session.scalar(
            select(ShopSetting.shop_id).where(ShopSetting.shop_id == shop_id, ShopSetting.key == KEY)
        )
    )
