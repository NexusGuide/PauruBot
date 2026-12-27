from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.models import Customer, Order
from paurubot.i18n import Texts

from . import number, pending, router


@router.message(Command("reserveservice"))
async def handle_byservice(
    message: Message, command: CommandObject, session: AsyncSession, t: Texts, customer: Customer
) -> None:

    key = number(command.args)
    rows = (
        await session.execute(pending(customer.shop_id, customer.id).where(Order.service_id == key).limit(20))
    ).all()
    lines = [t("reserve_byservice") + f" #{key}" if rows else t("reserve_empty") + "\n/reserveservice 456"]
    lines.extend(f"#{r.id} · {r.run_at:%Y-%m-%d %H:%M} · {r.amount:,}" for r in rows)
    await message.answer("\n".join(lines), parse_mode=None)
