from datetime import UTC

from aiogram.filters import Command, CommandObject
from aiogram.types import BufferedInputFile, Message
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.base import utcnow
from paurubot.db.models import Customer
from paurubot.i18n import Texts

from . import pending, router


@router.message(Command("reservecalendar"))
async def handle_calendar(
    message: Message, command: CommandObject, session: AsyncSession, t: Texts, customer: Customer
) -> None:

    rows = (await session.execute(pending(customer.shop_id, customer.id).limit(501))).all()
    if not rows or len(rows) > 500:
        await message.answer(t("reserve_empty") if not rows else t("reserve_calendar"))
        return
    lines = ["BEGIN:VCALENDAR", "VERSION:2.0", "PRODID:-//PauruBot//Renewals//EN"]
    for r in rows:
        start = r.run_at.astimezone(UTC)
        lines.extend(
            [
                "BEGIN:VEVENT",
                f"UID:r{customer.shop_id}-{r.id}@paurubot.local",
                f"DTSTAMP:{utcnow():%Y%m%dT%H%M%SZ}",
                f"DTSTART:{start:%Y%m%dT%H%M%SZ}",
                "DURATION:PT5M",
                f"SUMMARY:Renewal #{r.id}" + ("" if r.fixed else " (estimated)"),
                "END:VEVENT",
            ]
        )
    lines.append("END:VCALENDAR")
    await message.answer_document(
        BufferedInputFile(("\r\n".join(lines) + "\r\n").encode(), filename="renewals.ics")
    )
