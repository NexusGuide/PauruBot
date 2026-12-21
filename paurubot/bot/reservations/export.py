from datetime import UTC

from aiogram.filters import Command, CommandObject
from aiogram.types import BufferedInputFile, Message
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.bot.context import StaffIdentity
from paurubot.bot.utils import StaffOnly
from paurubot.db.models import Shop, StaffRole
from paurubot.i18n import Texts

from . import number, pending, router


@router.message(Command("reservecsv"), StaffOnly("orders.read"))
async def handle_export(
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
    import csv
    import io

    page = number(command.args or "1")
    if not 1 <= page <= 100000:
        await message.answer("/reservecsv 1")
        return
    rows = (await session.execute(pending(shop.id).offset((page - 1) * 1000).limit(1001))).all()
    if not rows:
        await message.answer(t("reserve_empty"))
        return
    out = io.StringIO()
    writer = csv.writer(out)
    writer.writerow(["order_id", "service_id", "scheduled_utc", "paid_toman", "fixed"])
    for r in rows[:1000]:
        writer.writerow([r.id, r.service_id, r.run_at.astimezone(UTC).isoformat(), r.amount, bool(r.fixed)])
    caption = t("reserve_export") + (f"\n/reservecsv {page + 1}" if len(rows) > 1000 else "")
    await message.answer_document(
        BufferedInputFile(out.getvalue().encode("utf-8-sig"), filename=f"renewals-{page}.csv"),
        caption=caption,
    )
