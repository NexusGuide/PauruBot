from datetime import timedelta

from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy import func, select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.bot.context import StaffIdentity
from paurubot.bot.utils import StaffOnly
from paurubot.db.base import utcnow
from paurubot.db.models import Shop, StaffRole
from paurubot.i18n import Texts

from . import pending, router


@router.message(Command("reservestats"), StaffOnly("orders.read"))
async def handle_report(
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
    q = pending(shop.id).order_by(None).subquery()
    now = utcnow()
    lines = [t("reserve_report")]
    for hours in (24, 72, 168, 720):
        count, total = (
            await session.execute(
                select(func.count(q.c.id), func.sum(q.c.amount)).where(
                    q.c.run_at >= now, q.c.run_at < now + timedelta(hours=hours)
                )
            )
        ).one()
        lines.append(f"{hours} h · {count} · {int(total or 0):,}")
    await message.answer("\n".join(lines), parse_mode=None)
