from aiogram import F, Router
from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core.club import history
from paurubot.db.models import Customer
from paurubot.i18n import Texts

router = Router(name="club")


@router.message(Command("points"), F.chat.type == "private")
async def points(
    message: Message, command: CommandObject, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    arg = (command.args or "").strip()
    if arg and (not arg.isdecimal() or len(arg) > 18):
        await message.answer("/points")
        return
    entries = await history(session, customer, int(arg) if arg else None)
    title = "امتیاز باشگاه" if t.locale == "fa" else "Club points"
    lines = [f"{title} · {customer.club_points}"]
    for r in entries[:10]:
        lines.append(f"{r.created_at:%Y-%m-%d} · {r.delta:+} → {r.balance} · {r.reason}")
    if len(entries) > 10:
        lines.append(f"/points {entries[9].id}")
    await message.answer("\n".join(lines), parse_mode=None)
