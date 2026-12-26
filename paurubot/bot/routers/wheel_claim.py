from aiogram import F, Router
from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.bot.utils import StaffOnly
from paurubot.core import wheel_delivery
from paurubot.db.models import Customer, Shop
from paurubot.i18n import Texts

router = Router(name="wheel_claim")
router.message.filter(F.chat.type == "private")


def num(v: str) -> int:
    return int(v) if v.isdecimal() and len(v) <= 10 and int(v) <= 2147483647 else 0


@router.message(Command("wheelclaim"))
async def claim(
    message: Message, command: CommandObject, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    args = (command.args or "").split()
    if len(args) != 2 or not all(num(v) for v in args):
        await message.answer("/wheelclaim 123 456")
        return
    o = await wheel_delivery.claim(session, customer, num(args[0]), num(args[1]))
    await message.answer(t("wheel_queued", oid=o.id) if o else t("wheel_unavailable"))


@router.message(Command("wheeltargets"))
async def targets(
    message: Message, command: CommandObject, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    args = (command.args or "").split()
    if not 1 <= len(args) <= 2 or not all(num(v) for v in args):
        await message.answer("/wheeltargets 123")
        return
    wid = num(args[0])
    ids = await wheel_delivery.targets(session, customer, wid, num(args[1]) if len(args) == 2 else 0)
    lines = [f"/wheelclaim {wid} {sid}" for sid in ids[:10]]
    if len(ids) > 10:
        lines.append(f"/wheeltargets {wid} {ids[9]}")
    await message.answer("\n".join(lines) or t("wheel_unavailable"))


@router.message(Command("wheelwins"))
async def history(
    message: Message, command: CommandObject, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    from sqlalchemy import select

    from paurubot.bot.routers.growth import _prize_text
    from paurubot.db.models import Order

    rows = await wheel_delivery.history(session, customer, num((command.args or "").strip()))
    ids = [(r.delivery or {}).get("order_id") for r in rows[:10]]
    states = {
        o.id: o.status.value
        for o in await session.scalars(
            select(Order).where(
                Order.shop_id == customer.shop_id,
                Order.customer_id == customer.id,
                Order.source == "wheel",
                Order.id.in_(ids),
            )
        )
    }
    lines = []
    for row in rows[:10]:
        oid = (row.delivery or {}).get("order_id")
        item = _prize_text(t, {"kind": row.kind, "value": row.value})
        action = (
            t("wheel_tracking", oid=oid, status=states.get(oid, "-")) if oid else f"/wheeltargets {row.id}"
        )
        if not oid and wheel_delivery.expired(row):
            action = t("wheel_elapsed")
        lines.append(f"{item}\n{action}")
    if len(rows) > 10:
        lines.append(f"/wheelwins {rows[9].id}")
    await message.answer("\n".join(lines) or t("wheel_empty"))


@router.message(Command("wheelstats"), StaffOnly("reports.read"))
async def stats(message: Message, session: AsyncSession, shop: Shop, t: Texts) -> None:
    rows = await wheel_delivery.stats(session, shop.id)
    lines = [
        t(
            "wheel_stats",
            kind=t(f"adm_grw_kind_{kind}"),
            state=status if status != "-" else t("wheel_no_order"),
            count=count,
            total=total,
        )
        for kind, status, count, total in rows
    ]
    await message.answer("\n".join(lines) or t("wheel_empty"))
