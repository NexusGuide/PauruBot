from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.base import utcnow
from paurubot.db.models import Customer, Job, Order
from paurubot.i18n import Texts

from . import number, pending, router


async def activate(db: AsyncSession, c: Customer, key: int) -> bool:
    from paurubot.audit.log import Actor, record

    row = (
        await db.execute(
            pending(c.shop_id, c.id)
            .where(Order.id == key, Job.run_at > utcnow())
            .with_for_update(of=[Order, Job])
        )
    ).first()
    if not row:
        return False
    job = await db.scalar(
        select(Job)
        .where(Job.dedupe_key == f"order:{key}:provision")
        .execution_options(populate_existing=True)
    )
    order = await db.get(Order, key, populate_existing=True)
    if not job or not order:
        return False
    job.run_at = utcnow()
    order.params = {
        **order.params,
        "queued_until": job.run_at.isoformat(),
        "queued_start_at": job.run_at.isoformat(),
        "fixed_start": False,
    }
    await record(
        db,
        shop_id=c.shop_id,
        actor=Actor("customer", c.id),
        action="renewal.advance",
        entity="order",
        entity_id=key,
        before={"scheduled": row.run_at.isoformat()},
        after={"scheduled": job.run_at.isoformat()},
    )
    await db.flush()
    return True


@router.message(Command("reservenow"))
async def handle_activate(
    message: Message, command: CommandObject, session: AsyncSession, t: Texts, customer: Customer
) -> None:

    args = (command.args or "").split()
    if not args or not number(args[0]):
        await message.answer("/reservenow 123")
        return
    key = number(args[0])
    if len(args) == 1:
        row = (
            await session.execute(
                pending(customer.shop_id, customer.id).where(Order.id == key, Job.run_at > utcnow())
            )
        ).first()
        if not row:
            await message.answer(t("reserve_empty"))
            return
        await message.answer(
            t("reserve_activate") + f"\n#{key} · {row.run_at:%Y-%m-%d %H:%M} UTC\n/reservenow {key} NOW",
            parse_mode=None,
        )
        return
    if args[1:] != ["NOW"] or not await activate(session, customer, key):
        await message.answer(t("reserve_empty"))
        return
    await message.answer(t("order_processing"))
