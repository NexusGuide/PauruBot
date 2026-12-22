from aiogram import F, Router
from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core import pauses
from paurubot.db.models import Customer
from paurubot.i18n import Texts

router = Router(name="pause")
router.message.filter(F.chat.type == "private")


def num(v: str) -> int:
    return int(v) if v.isdecimal() and len(v) <= 18 else 0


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
