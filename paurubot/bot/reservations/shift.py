from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.base import utcnow
from paurubot.db.models import Customer, Job, Order
from paurubot.i18n import Texts

from . import number, pending, router


@router.message(Command("reserveshift"))
async def handle_shift(
    message: Message, command: CommandObject, session: AsyncSession, t: Texts, customer: Customer
) -> None:

    from paurubot.audit.log import Actor, record
    from paurubot.core import orders

    parts = (command.args or "").split()
    if len(parts) not in (2, 3):
        await message.answer("/reserveshift 123 2027-01-20T08:00+03:30")
        return
    key = number(parts[0])
    row = (
        await session.execute(
            pending(customer.shop_id, customer.id)
            .where(Order.id == key, Job.run_at > utcnow(), Order.params["fixed_start"].as_boolean().is_(True))
            .with_for_update(of=[Job, Order])
        )
    ).first()
    if not row:
        await message.answer(t("reserve_empty"))
        return
    order = await session.get(Order, key, populate_existing=True)
    job = await session.scalar(
        select(Job)
        .where(Job.dedupe_key == f"order:{key}:provision")
        .execution_options(populate_existing=True)
    )
    if not order or not job:
        return
    from datetime import datetime

    try:
        when = orders.normalize_renew_start_at(datetime.fromisoformat(parts[1]))
        if when >= row.run_at:
            raise ValueError
    except (ValueError, OverflowError, orders.OrderError):
        await message.answer(t("renew_start_at_invalid"))
        return
    confirm = f"/reserveshift {key} {when.isoformat()} YES"
    if len(parts) != 3 or parts[-1] != "YES":
        await message.answer(t("reserve_shift") + f"\n{when:%Y-%m-%d %H:%M} UTC\n{confirm}", parse_mode=None)
        return
    job.run_at = when
    order.params = {
        **order.params,
        "fixed_start": True,
        "queued_until": when.isoformat(),
        "queued_start_at": when.isoformat(),
    }
    await record(
        session,
        shop_id=customer.shop_id,
        actor=Actor("customer", customer.id),
        action="renewal.shift",
        entity="order",
        entity_id=key,
        before={"scheduled": row.run_at.isoformat()},
        after={"scheduled": when.isoformat()},
    )
    await session.flush()
    await message.answer(f"✓ #{key} · {when:%Y-%m-%d %H:%M} UTC")
