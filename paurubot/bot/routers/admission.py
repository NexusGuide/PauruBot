from aiogram import F, Router
from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.audit.log import Actor, record
from paurubot.bot.context import StaffIdentity
from paurubot.bot.utils import StaffOnly
from paurubot.core import admission
from paurubot.db.models import Shop, StaffRole
from paurubot.i18n import Texts

router = Router(name="admission")
router.message.filter(F.chat.type == "private", StaffOnly("customers.write"))


def number(s: str) -> int:
    return int(s) if s.isdecimal() and len(s) <= 10 and int(s) <= 2147483647 else 0


def manager(staff: StaffIdentity) -> bool:
    return staff.role in (StaffRole.ADMIN, StaffRole.OWNER) and staff.can("customers.write")


@router.message(Command("admissions"))
async def inbox(
    message: Message,
    command: CommandObject,
    session: AsyncSession,
    staff: StaffIdentity,
    shop: Shop,
    t: Texts,
) -> None:
    if not manager(staff):
        return
    rows = await admission.waiting(session, shop.id, number((command.args or "").strip()))
    lines = [
        t("admit_item", cid=c.id, tg=c.telegram_id, token=(c.admission or {})["token"]) for c in rows[:10]
    ]
    if len(rows) > 10:
        lines.append(f"/admissions {rows[9].id}")
    await message.answer("\n".join(lines) or t("admit_empty"))


@router.message(Command("admit"))
async def decide(
    message: Message,
    command: CommandObject,
    session: AsyncSession,
    staff: StaffIdentity,
    shop: Shop,
    t: Texts,
) -> None:
    if not manager(staff) or not message.from_user:
        return
    args = (command.args or "").split()
    if len(args) != 2 or not number(args[0]):
        await message.answer("/admit 123 token")
        return
    cid = number(args[0])
    ok = await admission.decide(session, shop.id, cid, args[1], message.from_user.id)
    if ok:
        await record(
            session,
            shop_id=shop.id,
            actor=Actor("staff", staff.id),
            action="admission.approved",
            entity="customer",
            entity_id=cid,
            after={"telegram_id": message.from_user.id},
        )
    await message.answer(t("admit_done" if ok else "admit_invalid"))


@router.message(Command("admitdeny"))
async def deny(
    message: Message,
    command: CommandObject,
    session: AsyncSession,
    staff: StaffIdentity,
    shop: Shop,
    t: Texts,
) -> None:
    if not manager(staff) or not message.from_user:
        return
    args = (command.args or "").split(maxsplit=2)
    if len(args) != 3 or not number(args[0]) or len(args[2]) > 160:
        await message.answer("/admitdeny 123 token reason")
        return
    cid = number(args[0])
    ok = await admission.decide(session, shop.id, cid, args[1], message.from_user.id, reason=args[2])
    if ok:
        await record(
            session,
            shop_id=shop.id,
            actor=Actor("staff", staff.id),
            action="admission.declined",
            entity="customer",
            entity_id=cid,
            after={"reason": args[2], "telegram_id": message.from_user.id},
        )
    await message.answer(t("admit_denied" if ok else "admit_invalid"))


@router.message(Command("admitreopen"))
async def reopen(
    message: Message,
    command: CommandObject,
    session: AsyncSession,
    staff: StaffIdentity,
    shop: Shop,
    t: Texts,
) -> None:
    if not manager(staff) or not message.from_user:
        return
    cid = number((command.args or "").strip())
    ok = await admission.reopen(session, shop.id, cid)
    if ok:
        await record(
            session,
            shop_id=shop.id,
            actor=Actor("staff", staff.id),
            action="admission.reopened",
            entity="customer",
            entity_id=cid,
            after={"telegram_id": message.from_user.id},
        )
    await message.answer(t("admit_reopened" if ok else "admit_invalid"))


@router.message(Command("admitfind"))
async def lookup(
    message: Message,
    command: CommandObject,
    session: AsyncSession,
    staff: StaffIdentity,
    shop: Shop,
    t: Texts,
) -> None:
    from paurubot.core import customers

    if not manager(staff):
        return
    arg = (command.args or "").strip()
    if not arg.isdecimal() or len(arg) > 18:
        await message.answer("/admitfind 123456789")
        return
    c = await customers.by_telegram(session, shop.id, int(arg))
    if not c or not c.admission:
        await message.answer(t("admit_invalid"))
        return
    data = c.admission
    if data["status"] == "pending":
        await message.answer(t("admit_item", cid=c.id, tg=c.telegram_id, token=data["token"]))
    else:
        await message.answer(
            t(
                "admit_lookup",
                cid=c.id,
                tg=c.telegram_id,
                status=t("admit_done" if data["status"] == "approved" else "admit_denied"),
            )
        )


@router.message(Command("admitstats"))
async def stats(message: Message, session: AsyncSession, staff: StaffIdentity, shop: Shop, t: Texts) -> None:
    if not manager(staff) or not staff.can("reports.read"):
        return
    data = await admission.counts(session, shop.id)
    await message.answer(
        t(
            "admit_counts",
            pending=data.get("pending", 0),
            approved=data.get("approved", 0),
            declined=data.get("declined", 0),
        )
    )
