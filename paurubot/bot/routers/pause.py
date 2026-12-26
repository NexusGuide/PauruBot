from datetime import UTC, datetime

from aiogram import F, Router
from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy import func, select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.audit.log import Actor, record
from paurubot.bot.context import StaffIdentity
from paurubot.bot.utils import StaffOnly
from paurubot.core import pauses
from paurubot.db.models import Customer, Service, ServiceStatus, Shop, StaffRole
from paurubot.i18n import Texts

router = Router(name="pause")
router.message.filter(F.chat.type == "private")


def num(v: str) -> int:
    return int(v) if v.isdecimal() and len(v) <= 10 and int(v) <= 2147483647 else 0


@router.message(Command("pause"))
async def pause(
    message: Message, command: CommandObject, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    args = (command.args or "").split()
    if not args or len(args) > 2 or not num(args[0]):
        await message.answer("/pause 123 1")
        return
    ok = await pauses.request(session, customer, num(args[0]), num(args[1]) if len(args) == 2 else 1)
    await message.answer(t("pause_pending" if ok else "pause_rejected"))


@router.message(Command("resume"))
async def resume(
    message: Message, command: CommandObject, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    sid = num((command.args or "").strip())
    if not sid:
        await message.answer("/resume 123")
        return
    ok = await pauses.resume(session, customer, sid)
    await message.answer(t("pause_pending" if ok else "pause_rejected"))


def stamp(seconds: int) -> str:
    return datetime.fromtimestamp(seconds, UTC).strftime("%Y-%m-%d %H:%M UTC")


def line(s: Service, t: Texts) -> str:
    state = s.pause_state or {}
    return t(
        "pause_held" if state.get("held") else "pause_wait",
        sid=s.id,
        end=stamp(state["until"]),
        hours=round(state["remaining"] / 3600, 2),
    )


@router.message(Command("pausestatus"))
async def status(message: Message, session: AsyncSession, customer: Customer, t: Texts) -> None:
    rows = await session.scalars(
        select(Service)
        .where(
            Service.shop_id == customer.shop_id,
            Service.customer_id == customer.id,
            Service.status != ServiceStatus.DELETED,
            Service.pause_state["until"].as_integer().is_not(None),
        )
        .order_by(Service.id.desc())
        .limit(10)
    )
    await message.answer(
        "\n".join(line(s, t) for s in rows if (s.pause_state or {}).get("owner") == customer.id)
        or t("pause_empty")
    )


@router.message(Command("staffpause", "staffresume"), StaffOnly("services.write"))
async def manage(
    message: Message,
    command: CommandObject,
    session: AsyncSession,
    shop: Shop,
    staff: StaffIdentity,
    t: Texts,
) -> None:
    if staff.role not in (StaffRole.ADMIN, StaffRole.OWNER):
        return
    release = command.command == "staffresume"
    args = (command.args or "").split(maxsplit=1 if release else 2)
    if len(args) != (2 if release else 3) or not num(args[0]) or len(args[-1]) > 240:
        await message.answer("/staffpause 123 1 reason\n/staffresume 123 reason")
        return
    sid = num(args[0])
    c = await session.scalar(
        select(Customer)
        .join(Service, Service.customer_id == Customer.id)
        .where(Customer.shop_id == shop.id, Service.shop_id == shop.id, Service.id == sid)
    )
    ok = False
    if c:
        ok = (
            await pauses.resume(session, c, sid, staff=True)
            if release
            else await pauses.request(session, c, sid, num(args[1]), args[-1])
        )
    if ok:
        await record(
            session,
            shop_id=shop.id,
            actor=Actor("staff", staff.id),
            action="service.resume_requested" if release else "service.pause_requested",
            entity="service",
            entity_id=sid,
            after={
                "reason": args[-1],
                "days": 0 if release else num(args[1]),
                "telegram_id": message.from_user.id if message.from_user else None,
            },
        )
    await message.answer(t("pause_pending" if ok else "pause_rejected"))


@router.message(Command("pauselist"), StaffOnly("services.write"))
async def listing(
    message: Message,
    command: CommandObject,
    session: AsyncSession,
    shop: Shop,
    staff: StaffIdentity,
    t: Texts,
) -> None:
    if staff.role not in (StaffRole.ADMIN, StaffRole.OWNER):
        return
    filters = (
        Service.shop_id == shop.id,
        Service.status != ServiceStatus.DELETED,
        Service.pause_state["until"].as_integer().is_not(None),
    )
    total = await session.scalar(select(func.count(Service.id)).where(*filters)) or 0
    page = min(max(1, num((command.args or "").strip())), max(1, (total + 9) // 10))
    rows = await session.scalars(
        select(Service).where(*filters).order_by(Service.id).offset(10 * (page - 1)).limit(10)
    )
    lines = [t("pause_list", total=total, page=page), *(line(s, t) for s in rows)]
    if page * 10 < total:
        lines.append(f"/pauselist {page + 1}")
    await message.answer("\n".join(lines))


@router.message(Command("pausehistory"))
async def history(
    message: Message, command: CommandObject, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    sid = num((command.args or "").strip())
    if not sid:
        await message.answer("/pausehistory 123")
        return
    data = await session.scalar(
        select(Service.pause_state).where(
            Service.shop_id == customer.shop_id, Service.customer_id == customer.id, Service.id == sid
        )
    )
    rows = data.get("history", []) if data and data.get("owner") == customer.id else []
    await message.answer(
        "\n".join(
            t(
                "pause_past",
                start=stamp(row["start"]),
                end=stamp(row["end"]),
                hours=round(row["remaining"] / 3600, 2),
            )
            for row in reversed(rows[-20:])
        )
        or t("pause_empty")
    )
