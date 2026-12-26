from datetime import timedelta

from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.base import utcnow
from paurubot.db.models import Customer, Job, Order
from paurubot.i18n import Texts

from . import number, pending, router


@router.message(Command("reserveremind"))
async def handle_reminder(
    message: Message, command: CommandObject, session: AsyncSession, t: Texts, customer: Customer
) -> None:

    from paurubot.worker import queue

    key = number(command.args)
    row = (
        await session.execute(
            pending(customer.shop_id, customer.id).where(
                Order.id == key, Job.run_at > utcnow() + timedelta(hours=1)
            )
        )
    ).first()
    if not row:
        await message.answer(t("reserve_empty") + "\n/reserveremind 123")
        return
    await queue.enqueue(
        session,
        "notify",
        "reserve_notice",
        {"order_id": key, "customer_id": customer.id, "time": row.run_at.isoformat()},
        shop_id=customer.shop_id,
        run_at=row.run_at - timedelta(hours=1),
        dedupe_key=f"reserve-notice:{key}:{row.run_at.isoformat()}",
    )
    await message.answer(t("reserve_reminder") + f" #{key}")
