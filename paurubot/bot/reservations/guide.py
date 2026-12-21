from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.models import Customer
from paurubot.i18n import Texts

from . import router


@router.message(Command("reservehelp"))
async def handle_guide(
    message: Message, command: CommandObject, session: AsyncSession, t: Texts, customer: Customer
) -> None:

    from importlib.util import find_spec

    lines = [t("reserve_guide")]
    for feature, example in [
        ("calendar", "reservecalendar"),
        ("event", "reserveevent 123"),
        ("check", "reservecheck 123"),
        ("reminder", "reserveremind 123"),
        ("unsubscribe", "reserveoff 123"),
        ("reminders", "myreminders"),
        ("activate", "reservenow 123"),
        ("shift", "reserveshift 123 2027-01-20T08:00+03:30"),
        ("flex", "reserveflex 123"),
        ("byservice", "reserveservice 456"),
    ]:
        if find_spec(f"{__package__}.{feature}"):
            lines.append("/" + example)
    await message.answer("\n".join(lines), parse_mode=None)
