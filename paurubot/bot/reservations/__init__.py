from datetime import datetime
from importlib import import_module
from importlib.util import find_spec

from aiogram import F, Router
from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy import Select, String, cast, select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.models import Customer, Job, JobStatus, Order, OrderKind, OrderStatus, Service
from paurubot.i18n import Texts

router = Router(name="reservations")
router.message.filter(F.chat.type == "private")


def pending(shop: int, owner: int | None = None) -> Select[int, int | None, int, datetime, bool]:
    q = (
        select(
            Order.id,
            Order.service_id,
            Order.amount,
            Job.run_at,
            Order.params["fixed_start"].as_boolean().label("fixed"),
        )
        .select_from(Order)
        .join(Job, Job.dedupe_key == ("order:" + cast(Order.id, String) + ":provision"))
        .join(Service, Service.id == Order.service_id)
        .where(
            Order.shop_id == shop,
            Job.shop_id == shop,
            Service.shop_id == shop,
            Service.customer_id == Order.customer_id,
            Order.kind == OrderKind.RENEW,
            Order.status == OrderStatus.PAID,
            Order.params["queued"].as_boolean().is_(True),
            Job.status == JobStatus.QUEUED,
        )
    )
    if owner is not None:
        q = q.where(Order.customer_id == owner)
    return q.order_by(Job.run_at, Order.id)


def number(raw: str | None) -> int:
    val = (raw or "").strip()
    return int(val) if val.isdecimal() and len(val) <= 18 else 0


@router.message(Command("reservations"))
async def mine(
    message: Message, command: CommandObject, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    page = number(command.args or "1")
    if not 1 <= page <= 100000:
        await message.answer("/reservations 1")
        return
    rows = (
        await session.execute(pending(customer.shop_id, customer.id).offset((page - 1) * 10).limit(11))
    ).all()
    lines = [t("reserve_title") if rows else t("reserve_empty")]
    for r in rows[:10]:
        lines.append(
            f"#{r.id} · {r.service_id} · {r.run_at:%Y-%m-%d %H:%M} · {r.amount:,} · "
            + t("reserve_fixed" if r.fixed else "reserve_flexible")
        )
    if len(rows) > 10:
        lines.append(f"/reservations {page + 1}")
    await message.answer("\n".join(lines), parse_mode=None)


for feature in (
    "calendar",
    "report",
    "late",
    "export",
    "activate",
    "reminder",
    "unsubscribe",
    "guide",
    "event",
    "check",
    "reminders",
    "shift",
    "flex",
    "byservice",
    "health",
):
    path = f"{__name__}.{feature}"
    if find_spec(path):
        import_module(path)
