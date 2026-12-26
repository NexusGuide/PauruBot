from aiogram import F, Router
from aiogram.filters import Command, CommandObject
from aiogram.types import Message
from sqlalchemy import func, select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.audit.log import Actor, record
from paurubot.bot.context import StaffIdentity, resolve_staff
from paurubot.bot.utils import StaffOnly
from paurubot.config import get_settings
from paurubot.core import catalog, orders, partner_bots, settings
from paurubot.core.formatting import esc
from paurubot.db.base import utcnow
from paurubot.db.models import Customer, Order, OrderKind, OrderStatus, Shop, ShopStatus, StaffRole
from paurubot.i18n import Texts

router = Router(name="staff_self")
router.message.filter(F.chat.type == "private", StaffOnly("services.write"), StaffOnly("wallet.adjust"))


def allowed(staff: StaffIdentity | None) -> bool:
    return bool(
        staff
        and staff.role in (StaffRole.OWNER, StaffRole.ADMIN)
        and staff.can("services.write")
        and staff.can("wallet.adjust")
    )


async def issue(db: AsyncSession, shop: Shop, c: Customer, telegram_id: int, pid: int) -> Order | None:
    if (
        shop.id != c.shop_id
        or shop.status != ShopStatus.ACTIVE
        or shop.reseller_profile_id
        or shop.own_account_id
        or partner_bots.is_partner_shop(shop)
    ):
        return None
    if c.telegram_id != telegram_id or c.is_banned or c.is_reseller:
        return None
    staff = await resolve_staff(db, shop.id, telegram_id)
    if not staff or not allowed(staff):
        return None
    cfg = await settings.load(db, shop.id)
    if cfg["staff_self_plans"] and pid not in cfg["staff_self_plans"]:
        return None
    if not cfg.get("staff_self_enabled"):
        return None
    if not await db.scalar(
        select(Customer.id)
        .where(
            Customer.id == c.id,
            Customer.shop_id == shop.id,
            Customer.telegram_id == telegram_id,
            Customer.is_banned.is_(False),
        )
        .with_for_update()
    ):
        return None
    now = utcnow()
    start = now.astimezone(get_settings().tz).replace(day=1, hour=0, minute=0, second=0, microsecond=0)
    used = await db.scalar(
        select(func.count(Order.id)).where(
            Order.shop_id == shop.id,
            Order.customer_id == c.id,
            Order.source == "staff_self",
            Order.created_at >= start,
            Order.status.not_in([OrderStatus.CANCELED, OrderStatus.REFUNDED, OrderStatus.FAILED]),
        )
    )
    if (used or 0) >= cfg["staff_self_quota"]:
        return None
    plan = await catalog.get_plan(db, shop.id, pid, c)
    if (
        not plan
        or plan.delivery != "panel"
        or not plan.panel
        or plan.panel.shop_id != shop.id
        or plan.panel.national_mode
        or not plan.panel.is_active
    ):
        return None
    async with db.begin_nested():
        draft = await orders.draft(db, c, OrderKind.PURCHASE, plan=plan)
        if draft.params.get("stock_plan_id"):
            return None
        order = await orders.create(db, c, draft, source="staff_self")
        order.params = {**order.params, "staff_self_price": order.amount}
        order.amount = 0
        await db.flush()
        await orders.settle_from_wallet(db, order.id)
        await record(
            db,
            shop_id=shop.id,
            actor=Actor("staff", staff.id),
            action="staff.personal_service",
            entity="order",
            entity_id=order.id,
            after={
                "customer_id": c.id,
                "telegram_id": telegram_id,
                "plan_id": pid,
                "list_price": order.base_price,
            },
        )
    return order


@router.message(Command("staffservice"))
async def request(
    message: Message,
    command: CommandObject,
    session: AsyncSession,
    shop: Shop,
    customer: Customer,
    staff: StaffIdentity,
    t: Texts,
) -> None:
    if not message.from_user or not allowed(staff):
        return
    args = (command.args or "").split()
    if not args or not args[0].isdecimal() or len(args[0]) > 10 or int(args[0]) > 2147483647:
        await message.answer("/staffservice 123")
        return
    pid = int(args[0])
    if args[1:] != ["confirm"]:
        plan = await catalog.get_plan(session, shop.id, pid, customer)
        cfg = await settings.load(session, shop.id)
        if (
            plan
            and cfg["staff_self_enabled"]
            and (not cfg["staff_self_plans"] or pid in cfg["staff_self_plans"])
        ):
            await message.answer(t("staff_self_ask", pid=pid, title=esc(plan.title)))
        else:
            await message.answer(t("staff_self_no"))
        return
    try:
        o = await issue(session, shop, customer, message.from_user.id, pid)
    except orders.OrderError:
        o = None
    await message.answer(t("staff_self_ok", oid=o.id) if o else t("staff_self_no"))


@router.message(Command("stafforders"))
async def history(
    message: Message,
    command: CommandObject,
    session: AsyncSession,
    shop: Shop,
    customer: Customer,
    staff: StaffIdentity,
    t: Texts,
) -> None:
    if (
        not allowed(staff)
        or not message.from_user
        or customer.telegram_id != message.from_user.id
        or customer.shop_id != shop.id
    ):
        return
    raw = (command.args or "").strip()
    before = int(raw) if raw.isdecimal() and len(raw) <= 10 and int(raw) <= 2147483647 else 0
    query = select(Order).where(
        Order.shop_id == shop.id, Order.customer_id == customer.id, Order.source == "staff_self"
    )
    if before:
        query = query.where(Order.id < before)
    rows = list(await session.scalars(query.order_by(Order.id.desc()).limit(11)))
    lines = [
        t("staff_order_line", oid=o.id, plan=o.plan_id or "-", sid=o.service_id or "-", status=o.status.value)
        for o in rows[:10]
    ]
    if len(rows) > 10:
        lines.append(f"/stafforders {rows[9].id}")
    await message.answer("\n".join(lines) or t("staff_order_empty"))
