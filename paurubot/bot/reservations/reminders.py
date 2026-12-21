from datetime import timedelta

from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.models import Customer, Job, Order
from paurubot.i18n import Texts

from . import number, pending, router


@router.message(Command("myreminders"))
async def handle_reminders(
    message: Message, command: CommandObject, session: AsyncSession, t: Texts, customer: Customer
) -> None:

    from sqlalchemy import Interval, literal
    from sqlalchemy.orm import aliased

    from paurubot.db.models import JobStatus

    alert = aliased(Job)
    q = (
        pending(customer.shop_id, customer.id)
        .join(alert, alert.payload["order_id"].as_integer() == Order.id)
        .where(
            alert.shop_id == customer.shop_id,
            alert.status == JobStatus.QUEUED,
            alert.kind == "reserve_notice",
            alert.payload["customer_id"].as_integer() == customer.id,
            alert.run_at == Job.run_at - literal(timedelta(hours=1), type_=Interval()),
        )
    )
    page = number(command.args or "1")
    if not 1 <= page <= 100000:
        await message.answer("/myreminders 1")
        return
    rows = (await session.execute(q.offset((page - 1) * 20).limit(21))).all()
    lines = [t("reserve_reminders") if rows else t("reserve_empty")]
    lines.extend(f"#{r.id} · {r.run_at - timedelta(hours=1):%Y-%m-%d %H:%M}" for r in rows[:20])
    if len(rows) > 20:
        lines.append(f"/myreminders {page + 1}")
    await message.answer("\n".join(lines), parse_mode=None)
