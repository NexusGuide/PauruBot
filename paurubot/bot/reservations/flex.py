from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.base import utcnow
from paurubot.db.models import Customer, Job, Order
from paurubot.i18n import Texts

from . import number, pending, router


@router.message(Command("reserveflex"))
async def handle_flex(
    message: Message, command: CommandObject, session: AsyncSession, t: Texts, customer: Customer
) -> None:

    from paurubot.audit.log import Actor, record
    from paurubot.core import orders

    parts = (command.args or "").split()
    if len(parts) not in (1, 2):
        await message.answer("/reserveflex 123")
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
    from types import SimpleNamespace

    if not await orders.shop_settings.get(session, customer.shop_id, "renew_queue_when_active"):
        await message.answer(t("renew_start_at_unavailable"))
        return
    preview = SimpleNamespace(
        kind=order.kind,
        service_id=order.service_id,
        shop_id=order.shop_id,
        params={**order.params, "fixed_start": False},
    )
    from typing import cast

    when = await orders.queued_until(session, cast(Order, preview)) or utcnow()
    confirm = f"/reserveflex {key} YES"
    if len(parts) != 2 or parts[-1] != "YES":
        await message.answer(t("reserve_flex") + f"\n{when:%Y-%m-%d %H:%M} UTC\n{confirm}", parse_mode=None)
        return
    job.run_at = when
    order.params = {**order.params, "fixed_start": False, "queued_until": when.isoformat()}
    await record(
        session,
        shop_id=customer.shop_id,
        actor=Actor("customer", customer.id),
        action="renewal.flex",
        entity="order",
        entity_id=key,
        before={"scheduled": row.run_at.isoformat()},
        after={"scheduled": when.isoformat()},
    )
    await session.flush()
    await message.answer(f"✓ #{key} · {when:%Y-%m-%d %H:%M} UTC")
