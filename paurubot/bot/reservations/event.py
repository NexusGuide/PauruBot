from datetime import UTC

from aiogram.filters import Command, CommandObject
from aiogram.types import BufferedInputFile, Message
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.base import utcnow
from paurubot.db.models import Customer, Order
from paurubot.i18n import Texts

from . import number, pending, router


@router.message(Command("reserveevent"))
async def handle_event(
    message: Message, command: CommandObject, session: AsyncSession, t: Texts, customer: Customer
) -> None:

    row = (
        await session.execute(pending(customer.shop_id, customer.id).where(Order.id == number(command.args)))
    ).first()
    if not row:
        await message.answer(t("reserve_empty") + "\n/reserveevent 123")
        return
    lines = [
        "BEGIN:VCALENDAR",
        "VERSION:2.0",
        "PRODID:-//PauruBot//Renewals//EN",
        "BEGIN:VEVENT",
        f"UID:r{customer.shop_id}-{row.id}@paurubot.local",
        f"DTSTAMP:{utcnow():%Y%m%dT%H%M%SZ}",
        f"DTSTART:{row.run_at.astimezone(UTC):%Y%m%dT%H%M%SZ}",
        "DURATION:PT5M",
        f"SUMMARY:Renewal #{row.id}",
        "BEGIN:VALARM",
        "TRIGGER:-PT30M",
        "ACTION:DISPLAY",
        "DESCRIPTION:Renewal in 30 minutes",
        "END:VALARM",
        "END:VEVENT",
        "END:VCALENDAR",
    ]
    await message.answer_document(
        BufferedInputFile(("\r\n".join(lines) + "\r\n").encode(), filename=f"renewal-{row.id}.ics"),
        caption=t("reserve_event"),
    )
