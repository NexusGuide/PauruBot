from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.models import Customer, Job
from paurubot.i18n import Texts

from . import number, router


@router.message(Command("reserveoff"))
async def handle_unsubscribe(
    message: Message, command: CommandObject, session: AsyncSession, t: Texts, customer: Customer
) -> None:

    from paurubot.db.models import JobStatus

    key = number(command.args)
    if not key:
        await message.answer("/reserveoff 123")
        return
    jobs = (
        await session.scalars(
            select(Job)
            .where(
                Job.shop_id == customer.shop_id,
                Job.kind == "reserve_notice",
                Job.status == JobStatus.QUEUED,
                Job.payload["customer_id"].as_integer() == customer.id,
                Job.payload["order_id"].as_integer() == key,
            )
            .with_for_update()
        )
    ).all()
    for job in jobs:
        job.status = JobStatus.CANCELED
        job.dedupe_key = None
    await session.flush()
    await message.answer(t("reserve_unsubscribe") if jobs else t("reserve_empty"))
