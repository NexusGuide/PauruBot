from aiogram import F, Router
from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core.sale_gifts import claim
from paurubot.db.base import utcnow
from paurubot.db.models import Customer, Order, OrderStatus
from paurubot.i18n import Texts

router = Router(name="sale_gifts")
router.message.filter(F.chat.type == "private")


@router.message(Command("salegifts"))
async def gifts(
    message: Message, command: CommandObject, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    args = (command.args or "").split()
    if args:
        if len(args) != 2 or not all(a.isdecimal() and len(a) <= 18 for a in args):
            await message.answer(t("sg_help"))
            return
        ok = await claim(session, customer, int(args[0]), int(args[1]))
        await message.answer(t("sg_queued" if ok else "sg_unavailable"))
        return
    g = Order.params["sale_gift"]
    rows = await session.scalars(
        select(Order)
        .where(
            Order.shop_id == customer.shop_id,
            Order.customer_id == customer.id,
            Order.status == OrderStatus.COMPLETED,
            g["target"].as_integer().is_(None),
            (g["until"].as_float() == 0) | (g["until"].as_float() > int(utcnow().timestamp())),
        )
        .order_by(Order.id)
        .limit(30)
    )
    lines = [t("sg_help")]
    for o in rows:
        gift = o.params["sale_gift"]
        lines.append(f"#{o.id} · {gift['value']} {gift['mode']}")
    await message.answer("\n".join(lines), parse_mode=None)
