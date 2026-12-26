from aiogram import F, Router
from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core import wheel_delivery
from paurubot.db.models import Customer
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
