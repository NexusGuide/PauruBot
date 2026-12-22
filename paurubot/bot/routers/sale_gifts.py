from aiogram import F, Router
from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.bot.context import StaffIdentity
from paurubot.bot.utils import StaffOnly
from paurubot.core.sale_gifts import claim
from paurubot.db.base import utcnow
from paurubot.db.models import Customer, Order, OrderStatus, Shop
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


@router.message(Command("gifttargets"))
async def gifttargets(
    message: Message, command: CommandObject, session: AsyncSession, t: Texts, customer: Customer
) -> None:
    from paurubot.core.sale_gifts import available, target
    from paurubot.db.models import Service

    raw = (command.args or "").strip()
    if not raw.isdecimal() or len(raw) > 18:
        await message.answer("/gifttargets 123")
        return
    o = await session.scalar(
        select(Order).where(
            Order.id == int(raw), Order.customer_id == customer.id, Order.shop_id == customer.shop_id
        )
    )
    if not o or not available(o):
        await message.answer(t("sg_unavailable"))
        return
    rows = await session.scalars(
        select(Service)
        .where(Service.customer_id == customer.id, Service.shop_id == customer.shop_id)
        .order_by(Service.id.desc())
        .limit(100)
    )
    choices = [f"/salegifts {o.id} {s.id}" for s in rows if target(s, o.params["sale_gift"])]
    await message.answer(
        "\n".join([t("sg_targets"), *choices]) if choices else t("sg_unavailable"), parse_mode=None
    )


@router.message(Command("gifthistory"))
async def gifthistory(
    message: Message, command: CommandObject, session: AsyncSession, t: Texts, customer: Customer
) -> None:
    from paurubot.core.sale_gifts import available
    from paurubot.db.models import Job

    rows = await session.scalars(
        select(Order)
        .where(
            Order.shop_id == customer.shop_id,
            Order.customer_id == customer.id,
            Order.params["sale_gift"]["mode"].as_string().is_not(None),
        )
        .order_by(Order.id.desc())
        .limit(30)
    )
    lines = [t("sg_history")]
    for o in rows:
        gift = o.params["sale_gift"]
        status = (
            "available" if available(o) else "expired" if o.status == OrderStatus.COMPLETED else "revoked"
        )
        if gift.get("job"):
            job = await session.get(Job, gift["job"])
            status = (
                str(job.payload.get("outcome") or job.status.value)
                if job and job.shop_id == customer.shop_id
                else "archived"
            )
        lines.append(f"#{o.id} · {gift['value']} {gift['mode']} · {status}")
    await message.answer("\n".join(lines), parse_mode=None)


@router.message(Command("giftstats"), StaffOnly("reports.read"))
async def giftstats(
    message: Message,
    command: CommandObject,
    session: AsyncSession,
    t: Texts,
    shop: Shop,
    staff: StaffIdentity,
) -> None:
    from sqlalchemy import func

    from paurubot.db.models import StaffRole

    if staff.role not in (StaffRole.ADMIN, StaffRole.OWNER):
        return
    g = Order.params["sale_gift"]
    lines = [t("sg_stats")]
    for mode in ("gb", "days"):
        count, total, assigned = (
            await session.execute(
                select(
                    func.count(Order.id),
                    func.sum(g["value"].as_integer()),
                    func.count(g["target"].as_integer()),
                ).where(
                    Order.shop_id == shop.id,
                    Order.status == OrderStatus.COMPLETED,
                    g["month"].as_string() == utcnow().strftime("%Y-%m"),
                    g["mode"].as_string() == mode,
                )
            )
        ).one()
        lines.append(f"{mode} · {count} · {total or 0} · {assigned}")
    await message.answer("\n".join(lines), parse_mode=None)
