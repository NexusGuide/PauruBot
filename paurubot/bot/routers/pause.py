from datetime import UTC, datetime

from aiogram import F, Router
from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core import pauses
from paurubot.db.models import Customer, Service, ServiceStatus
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
