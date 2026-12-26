"""A tracked bot entry is an actual /start, not an impression or an unconfirmed tap."""

import secrets

from aiogram import Bot, F, Router
from aiogram.types import CallbackQuery, InlineKeyboardButton, InlineKeyboardMarkup
from sqlalchemy import distinct, func, select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.audit.log import Actor, record
from paurubot.db.models import AuditLog, Customer, Order, OrderKind, OrderStatus, Shop, TrustChannel
from paurubot.i18n import catalog

from . import Post, markup, number

router = Router(name="channel_entry")
RIGHT = "can_edit_messages"
HELP = (
    catalog("fa")["post_track_message_id_tap_replacement_label_mes"],
    catalog("en")["post_track_message_id_tap_replacement_label_mes"],
)


async def visit(db: AsyncSession, shop: int, customer: int, code: str, fresh: bool) -> None:
    if not 10 <= len(code) <= 40:
        return
    link = await db.scalar(
        select(AuditLog)
        .join(TrustChannel, TrustChannel.id == AuditLog.entity_id)
        .where(
            AuditLog.shop_id == shop,
            AuditLog.action == "post.link",
            AuditLog.after["code"].as_string() == code,
            TrustChannel.shop_id == shop,
            TrustChannel.is_active.is_(True),
        )
        .limit(1)
    )
    if not link or not link.after:
        return
    if not fresh:
        fresh = bool(
            await db.scalar(
                select(AuditLog.id)
                .where(
                    AuditLog.shop_id == shop,
                    AuditLog.action == "post.first_tap",
                    AuditLog.actor_id == customer,
                    AuditLog.entity_id == link.entity_id,
                    AuditLog.after["mid"].as_string() == str(link.after["mid"]),
                )
                .limit(1)
            )
        )
    await record(
        db,
        shop_id=shop,
        actor=Actor("customer", customer),
        action="post.new" if fresh else "post.visit",
        entity="trust_channel",
        entity_id=link.entity_id,
        after={"mid": link.after["mid"]},
    )


@router.callback_query(F.data.startswith("posttap_"))
async def tap(
    call: CallbackQuery,
    bot: Bot,
    shop: Shop,
    customer: Customer,
    is_new_customer: bool,
    session: AsyncSession,
) -> None:
    if not call.message or not call.data:
        await call.answer()
        return
    code = call.data[8:]
    source = await session.scalar(
        select(AuditLog)
        .join(TrustChannel, TrustChannel.id == AuditLog.entity_id)
        .where(
            AuditLog.shop_id == shop.id,
            AuditLog.action == "post.link",
            AuditLog.after["code"].as_string() == code,
            AuditLog.after["mid"].as_string() == str(call.message.message_id),
            TrustChannel.shop_id == shop.id,
            TrustChannel.chat_id == call.message.chat.id,
            TrustChannel.is_active.is_(True),
        )
        .limit(1)
    )
    if not source:
        await call.answer()
        return
    await record(
        session,
        shop_id=shop.id,
        actor=Actor("customer", customer.id),
        action="post.first_tap" if is_new_customer else "post.tap",
        entity="trust_channel",
        entity_id=source.entity_id,
        after={"mid": call.message.message_id},
    )
    await call.answer(url=f"https://t.me/{(await bot.me()).username}?start=post_{code}")


async def sales(ctx: Post, mid: int) -> int:
    # Each visit can credit only its first subsequent completed purchase.
    next_order = (
        select(Order.id)
        .where(
            Order.shop_id == ctx.shop,
            Order.customer_id == AuditLog.actor_id,
            Order.created_at >= AuditLog.created_at,
            Order.kind == OrderKind.PURCHASE,
            Order.amount > 0,
            Order.status == OrderStatus.COMPLETED,
        )
        .order_by(Order.created_at, Order.id)
        .limit(1)
        .correlate(AuditLog)
        .scalar_subquery()
    )
    visits = (
        select(
            AuditLog.id,
            AuditLog.created_at,
            AuditLog.entity_id,
            AuditLog.after["mid"].as_string().label("mid"),
            next_order.label("sale"),
        )
        .where(AuditLog.shop_id == ctx.shop, AuditLog.action.in_(["post.visit", "post.new"]))
        .subquery()
    )
    ranked = (
        select(
            visits.c.entity_id,
            visits.c.mid,
            func.row_number()
            .over(partition_by=visits.c.sale, order_by=[visits.c.created_at.desc(), visits.c.id.desc()])
            .label("rank"),
        )
        .where(visits.c.sale.is_not(None))
        .subquery()
    )
    return int(
        await ctx.db.scalar(
            select(func.count())
            .select_from(ranked)
            .where(ranked.c.rank == 1, ranked.c.entity_id == ctx.channel.id, ranked.c.mid == str(mid))
        )
        or 0
    )


async def run(ctx: Post, args: str, *, existing: InlineKeyboardMarkup | None = None) -> str:
    key, _, title = args.partition(" ")
    mid = number(key)
    title = title.strip()
    if title == "stats":
        count, unique, new = (
            await ctx.db.execute(
                select(
                    func.count(AuditLog.id),
                    func.count(distinct(AuditLog.actor_id)),
                    func.count(distinct(AuditLog.actor_id)).filter(AuditLog.action == "post.new"),
                ).where(
                    AuditLog.shop_id == ctx.shop,
                    AuditLog.action.in_(["post.new", "post.visit"]),
                    AuditLog.entity_id == ctx.channel.id,
                    AuditLog.after["mid"].as_string() == str(mid),
                )
            )
        ).one()
        taps = await ctx.db.scalar(
            select(func.count(AuditLog.id)).where(
                AuditLog.shop_id == ctx.shop,
                AuditLog.entity_id == ctx.channel.id,
                AuditLog.action.in_(["post.tap", "post.first_tap"]),
                AuditLog.after["mid"].as_string() == str(mid),
            )
        )
        purchased = await sales(ctx, mid)
        return catalog("fa" if ctx.fa else "en")["post_track_taps_taps_purchases_purchased_entrie"].format(
            taps=taps, purchased=purchased, count=count, unique=unique, new=new
        )
    counted = title.startswith("tap ")
    if counted:
        title = title[4:].strip()
    if not 1 <= len(title) <= 64:
        raise ValueError
    username = (await ctx.bot.me()).username
    if not username:
        raise ValueError
    code = secrets.token_urlsafe(16)
    link = f"https://t.me/{username}?start=post_{code}"
    keyboard = (
        InlineKeyboardMarkup(
            inline_keyboard=[[InlineKeyboardButton(text=title, callback_data="posttap_" + code)]]
        )
        if counted
        else markup([(title, link)])
    )
    if keyboard is None:
        raise ValueError
    if existing:
        keyboard = InlineKeyboardMarkup(
            inline_keyboard=[*existing.inline_keyboard, *keyboard.inline_keyboard]
        )
    await ctx.bot.edit_message_reply_markup(chat_id=ctx.chat, message_id=mid, reply_markup=keyboard)
    await record(
        ctx.db,
        shop_id=ctx.shop,
        actor=Actor("telegram", ctx.user),
        action="post.link",
        entity="trust_channel",
        entity_id=ctx.channel.id,
        after={"mid": mid, "code": code},
    )
    return catalog("fa" if ctx.fa else "en")["post_track_entry_button_installed"]
