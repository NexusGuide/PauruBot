from aiogram import F, Router
from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.audit.log import Actor, record
from paurubot.bot.context import StaffIdentity
from paurubot.bot.utils import StaffOnly
from paurubot.core import emergency, settings
from paurubot.db.base import utcnow
from paurubot.db.models import Customer, Order, Service, ServiceStatus, Shop, StaffRole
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


@router.message(Command("einbox"), StaffOnly("services.write"))
async def einbox(
    message: Message,
    command: CommandObject,
    session: AsyncSession,
    t: Texts,
    shop: Shop,
    staff: StaffIdentity,
) -> None:
    if not manager(staff):
        return
    after = number((command.args or "").strip())
    r = Service.emergency_review
    rows = list(
        await session.scalars(
            select(Service)
            .where(
                Service.shop_id == shop.id,
                Service.id > after,
                Service.status.in_([ServiceStatus.EXPIRED, ServiceStatus.LIMITED]),
                r["state"].as_string() == "pending",
                r["until"].as_integer() > int(utcnow().timestamp()),
                r["snapshot"][0].as_integer() == Service.customer_id,
            )
            .order_by(Service.id)
            .limit(11)
        )
    )
    lines = []
    for s in rows[:10]:
        data = s.emergency_review or {}
        cid, _, _, _, price, gb, hours = data["snapshot"]
        lines.append(t("review_row", sid=s.id, cid=cid, price=price, gb=gb, hours=hours, token=data["token"]))
    if len(rows) > 10:
        lines.append(f"/einbox {rows[9].id}")
    await message.answer("\n".join(lines) or t("emergency_empty"))


@router.message(Command("edecline"), StaffOnly("services.write"))
async def edecline(
    message: Message,
    command: CommandObject,
    session: AsyncSession,
    t: Texts,
    shop: Shop,
    staff: StaffIdentity,
) -> None:
    if not manager(staff):
        return
    args = (command.args or "").split(maxsplit=2)
    if len(args) != 3 or not number(args[0]) or len(args[2]) > 200:
        await message.answer("/edecline 123 token reason")
        return
    sid = number(args[0])
    ok = await emergency.approve(session, shop.id, sid, args[1], rejection=args[2])
    if ok:
        await record(
            session,
            shop_id=shop.id,
            actor=Actor("staff", staff.id),
            action="emergency.declined",
            entity="service",
            entity_id=sid,
            after={"reason": args[2], "telegram_id": message.from_user.id if message.from_user else None},
        )
    await message.answer(t("review_declined" if ok else "emergency_unavailable"))


@router.message(Command("ecancel"))
async def ecancel(
    message: Message, command: CommandObject, session: AsyncSession, t: Texts, customer: Customer
) -> None:
    args = (command.args or "").split()
    if len(args) != 2 or not number(args[0]):
        await message.answer("/ecancel 123 token")
        return
    ok = await emergency.cancel(session, customer, number(args[0]), args[1])
    await message.answer(t("review_canceled" if ok else "emergency_unavailable"))


@router.message(Command("estatus"))
async def estatus(
    message: Message, command: CommandObject, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    from html import escape

    sid = number((command.args or "").strip())
    if not sid:
        await message.answer("/estatus 123")
        return
    data = await session.scalar(
        select(Service.emergency_review).where(
            Service.id == sid, Service.shop_id == customer.shop_id, Service.customer_id == customer.id
        )
    )
    if not data or data["snapshot"][0] != customer.id:
        await message.answer(t("emergency_empty"))
        return
    left = data["until"] - int(utcnow().timestamp())
    if left <= 0:
        await message.answer(t("review_expired"))
    elif data["state"] == "declined":
        await message.answer(t("review_reason", reason=escape(data["reason"])))
    else:
        key = "review_ready" if data["state"] == "approved" else "review_open"
        await message.answer(t(key, sid=sid, token=data["token"], minutes=(left + 59) // 60))


@router.message(Command("eparked"), StaffOnly("services.write"))
async def eparked(
    message: Message,
    command: CommandObject,
    session: AsyncSession,
    t: Texts,
    shop: Shop,
    staff: StaffIdentity,
) -> None:
    if not manager(staff):
        return
    rows = await emergency.uncertain(session, shop.id, number((command.args or "").strip()))
    lines = [
        t("parked_pack", oid=o.id, cid=o.customer_id, sid=o.params.get("origin_service"), price=o.amount)
        for o in rows[:10]
    ]
    if len(rows) > 10:
        lines.append(f"/eparked {rows[9].id}")
    await message.answer("\n".join(lines) or t("emergency_empty"))


@router.message(Command("erecheck"), StaffOnly("services.write"))
async def erecheck(
    message: Message,
    command: CommandObject,
    session: AsyncSession,
    t: Texts,
    shop: Shop,
    staff: StaffIdentity,
) -> None:
    from paurubot.provisioning import lifecycle

    if not manager(staff) or not staff.can("payments.review"):
        return
    args = (command.args or "").split()
    oid = number(args[0]) if args else 0
    if not oid:
        await message.answer("/erecheck 123")
        return
    if args[1:] != ["confirm"]:
        await message.answer(t("rescue_check", oid=oid))
        return
    row = await session.scalar(
        select(Order)
        .where(
            Order.id == oid,
            Order.shop_id == shop.id,
            Order.source == "emergency",
            Order.params["create"]["parked"].as_boolean().is_(True),
        )
        .with_for_update()
    )
    if not row:
        await message.answer(t("emergency_empty"))
        return
    await record(
        session,
        shop_id=shop.id,
        actor=Actor("staff", staff.id),
        action="emergency.recheck",
        entity="order",
        entity_id=oid,
        after={"telegram_id": message.from_user.id if message.from_user else None},
    )
    result = await lifecycle.reconcile_purchase(session, oid)
    await message.answer(t("rescue_outcome", oid=oid, result=result))


@router.message(Command("estats"), StaffOnly("services.write"))
async def estats(message: Message, session: AsyncSession, t: Texts, shop: Shop, staff: StaffIdentity) -> None:
    if not manager(staff):
        return
    rows = await emergency.today(session, shop.id)
    await message.answer(
        "\n".join(t("rescue_stats", state=state, count=n, amount=a) for state, n, a in rows)
        or t("emergency_empty")
    )


@router.message(Command("eauto"))
async def auto_pack(
    message: Message, command: CommandObject, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    args = (command.args or "").split()
    if (
        len(args) in (2, 5)
        and args[0].isdecimal()
        and len(args[0]) <= 9
        and (
            args[1:] == ["off"]
            or (
                len(args) == 5
                and args[-1] == "confirm"
                and all(v.isdecimal() and len(v) <= 10 for v in args[1:4])
            )
        )
    ):
        ok = await emergency.consent(session, customer, int(args[0]), [int(v) for v in args[1:-1]])
        await message.answer(t("eauto_saved" if ok else "emergency_unavailable"))
        return
    cfg = await settings.load(session, customer.shop_id)
    await message.answer(
        t("eauto_help", price=cfg["emergency_price"], gb=cfg["emergency_gb"], hours=cfg["emergency_hours"])
    )
