from aiogram import F, Router
from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.audit.log import Actor, record
from paurubot.bot.context import StaffIdentity
from paurubot.bot.utils import StaffOnly
from paurubot.core import emergency, settings
from paurubot.db.models import Customer, Order, Shop, StaffRole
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
    receipt: list[str] = []
    order = await emergency.claim(
        session, customer.shop_id, customer.id, int(args[0]), confirmed=price, receipt=receipt
    )
    if receipt:
        await message.answer(t("rescue_wait", sid=int(args[0]), token=receipt[0]))
        return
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


def number(value: str) -> int:
    return int(value) if value.isdecimal() and len(value) <= 10 and int(value) <= 2147483647 else 0


def manager(staff: StaffIdentity) -> bool:
    return staff.role in (StaffRole.OWNER, StaffRole.ADMIN) and staff.can("services.write")


@router.message(Command("eapprove"), StaffOnly("services.write"))
async def approve(
    message: Message,
    command: CommandObject,
    session: AsyncSession,
    shop: Shop,
    staff: StaffIdentity,
    t: Texts,
) -> None:
    if not manager(staff):
        return
    args = (command.args or "").split()
    if len(args) != 2 or not number(args[0]):
        await message.answer("/eapprove 123 token")
        return
    sid = number(args[0])
    ok = await emergency.approve(session, shop.id, sid, args[1])
    if ok:
        await record(
            session,
            shop_id=shop.id,
            actor=Actor("staff", staff.id),
            action="emergency.approved",
            entity="service",
            entity_id=sid,
            after={"telegram_id": message.from_user.id if message.from_user else None},
        )
    await message.answer(t("rescue_done" if ok else "emergency_unavailable"))
