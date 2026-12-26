from aiogram import F, Router
from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core import emergency, settings
from paurubot.db.models import Customer, Order
from paurubot.i18n import Texts

router = Router(name="emergency")
router.message.filter(F.chat.type == "private")


@router.message(Command("emergency"))
async def request(
    message: Message, command: CommandObject, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    args = (command.args or "").split()
    if len(args) not in (1, 2) or not args[0].isdecimal() or len(args[0]) > 10 or int(args[0]) > 2147483647:
        await message.answer("/emergency 123")
        return
    cfg = await settings.load(session, customer.shop_id)
    price = cfg["emergency_price"]
    if price and cfg["emergency_enabled"] and args[1:] != [str(price)]:
        await message.answer(
            t(
                "emergency_quote",
                gb=cfg["emergency_gb"],
                hours=cfg["emergency_hours"],
                price=price,
                sid=int(args[0]),
            )
        )
        return
    if not price and len(args) > 1:
        await message.answer(t("emergency_unavailable"))
        return
    order = await emergency.claim(session, customer.shop_id, customer.id, int(args[0]), confirmed=price)
    await message.answer(t("emergency_pending" if order else "emergency_unavailable"))


@router.message(Command("emergencyhistory"))
async def history(message: Message, session: AsyncSession, customer: Customer, t: Texts) -> None:
    rows = await session.scalars(
        select(Order)
        .where(
            Order.shop_id == customer.shop_id, Order.customer_id == customer.id, Order.source == "emergency"
        )
        .order_by(Order.id.desc())
        .limit(10)
    )
    lines = [
        t(
            "emergency_row",
            oid=row.id,
            sid=row.params.get("origin_service"),
            pack=row.service_id or "-",
            price=row.amount,
            status=row.status.value,
        )
        for row in rows
    ]
    await message.answer("\n".join(lines) or t("emergency_empty"))
