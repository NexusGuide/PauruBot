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
