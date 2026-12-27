from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.bot.context import StaffIdentity
from paurubot.bot.utils import StaffOnly
from paurubot.db.models import Job, Order, Shop, StaffRole
from paurubot.i18n import Texts

from . import number, router


@router.message(Command("reservehealth"), StaffOnly("orders.read"))
async def handle_health(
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
    from sqlalchemy import String, cast, or_

    from paurubot.db.models import JobStatus, OrderKind, OrderStatus

    page = number(command.args or "1")
    if not 1 <= page <= 100000:
        await message.answer("/reservehealth 1")
        return
    stmt = (
        select(Order.id, Job.status)
        .select_from(Order)
        .outerjoin(
            Job,
            (Job.dedupe_key == ("order:" + cast(Order.id, String) + ":provision")) & (Job.shop_id == shop.id),
        )
        .where(
            Order.shop_id == shop.id,
            Order.kind == OrderKind.RENEW,
            Order.status == OrderStatus.PAID,
            Order.params["queued"].as_boolean().is_(True),
            or_(Job.id.is_(None), Job.status.not_in([JobStatus.RUNNING, JobStatus.QUEUED])),
        )
        .order_by(Order.id)
    )
    rows = (await session.execute(stmt.offset((page - 1) * 20).limit(21))).all()
    lines = [t("reserve_health") if rows else t("reserve_empty")]
    lines.extend(f"#{oid} · {status.value if status else '—'}" for oid, status in rows[:20])
    if len(rows) > 20:
        lines.append(f"/reservehealth {page + 1}")
    await message.answer("\n".join(lines), parse_mode=None)
