from aiogram import F, Router
from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.bot.utils import StaffOnly
from paurubot.core import surprise
from paurubot.db.models import Shop
from paurubot.i18n import Texts

router = Router(name="draw")
router.message.filter(F.chat.type == "private", StaffOnly("reports.read"))


@router.message(Command("drawledger"))
async def entries(
    message: Message, command: CommandObject, session: AsyncSession, shop: Shop, t: Texts
) -> None:
    value = (command.args or "").strip()
    before = int(value) if value.isdecimal() and len(value) <= 10 and int(value) <= 2147483647 else 0
    rows = await surprise.ledger(session, shop.id, before)
    lines = [
        t(
            "draw_row",
            oid=o.id,
            month=o.params["surprise"]["month"],
            rule=t("draw_fixed" if o.params["surprise"]["rule"] == "fixed" else "draw_percent"),
            amount=o.code_discount,
            status=o.status.value,
        )
        for o in rows[:10]
    ]
    if len(rows) > 10:
        lines.append(f"/drawledger {rows[9].id}")
    await message.answer("\n".join(lines) or t("draw_empty"))
