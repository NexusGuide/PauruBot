from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.models import Customer, Job, Order
from paurubot.i18n import Texts

from . import number, router


@router.message(Command("reservecheck"))
async def handle_check(
    message: Message, command: CommandObject, session: AsyncSession, t: Texts, customer: Customer
) -> None:

    from paurubot.db.models import OrderKind

    key = number(command.args)
    order = await session.scalar(
        select(Order).where(
            Order.id == key,
            Order.customer_id == customer.id,
            Order.shop_id == customer.shop_id,
            Order.kind == OrderKind.RENEW,
            Order.params["queued"].as_boolean().is_(True),
        )
    )
    if not order:
        await message.answer(t("reserve_empty") + "\n/reservecheck 123")
        return
    job = await session.scalar(
        select(Job).where(Job.shop_id == customer.shop_id, Job.dedupe_key == f"order:{key}:provision")
    )
    lines = [
        t("reserve_check"),
        f"#{key} · {order.service_id or '—'} · {order.amount:,}",
        t(f"order_state_{order.status.value}"),
    ]
    if job:
        lines.append(f"{job.status.value} · {job.run_at:%Y-%m-%d %H:%M} UTC")
    await message.answer("\n".join(lines), parse_mode=None)
