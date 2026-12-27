from datetime import timedelta

from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.bot.context import StaffIdentity
from paurubot.bot.utils import StaffOnly
from paurubot.db.base import utcnow
from paurubot.db.models import Job, Shop, StaffRole
from paurubot.i18n import Texts

from . import number, pending, router


@router.message(Command("reservelate"), StaffOnly("orders.read"))
async def handle_late(
    message: Message,
    command: CommandObject,
    session: AsyncSession,
    t: Texts,
    shop: Shop,
    staff: StaffIdentity,
) -> None:
    if staff.role not in (StaffRole.ADMIN, StaffRole.OWNER):
        await message.answer(t("reserve_empty"))
        return
    now = utcnow()
    page = number(command.args or "1")
    if not 1 <= page <= 100000:
        await message.answer("/reservelate 1")
        return
    rows = (
        await session.execute(
            pending(shop.id).where(Job.run_at < now - timedelta(minutes=15)).offset((page - 1) * 20).limit(21)
        )
    ).all()
    lines = [t("reserve_late") if rows else t("reserve_empty")]
    for r in rows[:20]:
        lines.append(f"#{r.id} · {r.service_id} · {int((now - r.run_at).total_seconds() // 60)}")
    if len(rows) > 20:
        lines.append(f"/reservelate {page + 1}")
    await message.answer("\n".join(lines), parse_mode=None)
