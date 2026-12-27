from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core.club import post
from paurubot.db.models import Customer, Order, OrderKind, OrderStatus
from paurubot.db.models.growth import ClubEntry
from paurubot.i18n import catalog


async def award(db: AsyncSession, order: Order, unit: int) -> None:
    if (
        unit <= 0
        or order.amount < unit
        or order.status != OrderStatus.COMPLETED
        or order.kind not in {OrderKind.PURCHASE, OrderKind.RENEW}
    ):
        return
    c = await db.get(Customer, order.customer_id)
    if c and c.shop_id == order.shop_id and not c.is_reseller:
        await post(
            db,
            c,
            order.amount // unit,
            f"order:{order.id}",
            f"{catalog(c.locale or 'fa')['sale_points_order']} #{order.id}",
        )


async def reverse(db: AsyncSession, order: Order) -> None:
    if order.status != OrderStatus.REFUNDED:
        return
    delta = await db.scalar(
        select(ClubEntry.delta).where(
            ClubEntry.shop_id == order.shop_id,
            ClubEntry.customer_id == order.customer_id,
            ClubEntry.event == f"order:{order.id}",
        )
    )
    if delta:
        c = await db.get(Customer, order.customer_id)
        if c and c.shop_id == order.shop_id:
            await post(
                db,
                c,
                -delta,
                f"refund:{order.id}",
                f"{catalog(c.locale or 'fa')['sale_points_refund']} #{order.id}",
            )
