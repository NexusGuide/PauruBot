"""Automatic entry buttons on opted-in trust channels."""

from aiogram import Bot
from aiogram.exceptions import TelegramAPIError
from aiogram.types import Message
from sqlalchemy import select
from sqlalchemy.dialects.postgresql import insert
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.models import Shop, ShopSetting, TrustChannel
from paurubot.i18n import catalog

from . import Post, track

RIGHT = "can_edit_messages"
HELP = (catalog("fa")["post_auto0"], catalog("en")["post_auto0"])


async def run(ctx: Post, args: str) -> str:
    if not args.strip():
        from html import escape

        cfg = await ctx.db.scalar(
            select(ShopSetting.value).where(
                ShopSetting.shop_id == ctx.shop, ShopSetting.key == f"post_auto_{ctx.channel.id}"
            )
        )
        if not cfg:
            return "off"
        return ("tap " if cfg.get("tap") else "link ") + escape(cfg["title"])
    mode, _, label = args.strip().partition(" ")
    title = label.strip() if mode in {"link", "tap"} else args.strip()
    if not 1 <= len(title) <= 64 or title == "stats" or title.startswith("tap "):
        raise ValueError
    value = {"title": title, "user": ctx.user, "tap": mode == "tap"} if title != "off" else {}
    await ctx.db.execute(
        insert(ShopSetting)
        .values(shop_id=ctx.shop, key=f"post_auto_{ctx.channel.id}", value=value)
        .on_conflict_do_update(index_elements=["shop_id", "key"], set_={"value": value})
    )
    return ctx.tr(catalog("fa")["post_auto1"], catalog("en")["post_auto1"])


async def install(message: Message, db: AsyncSession, shop: Shop, bot: Bot) -> None:
    if message.media_group_id or not (
        message.text
        or message.photo
        or message.video
        or message.document
        or message.audio
        or message.animation
        or message.voice
        or message.video_note
        or message.poll
        or message.location
        or message.contact
        or message.sticker
    ):
        return
    channel = await db.scalar(
        select(TrustChannel).where(
            TrustChannel.shop_id == shop.id,
            TrustChannel.chat_id == message.chat.id,
            TrustChannel.is_active.is_(True),
        )
    )
    if not channel:
        return
    cfg = await db.scalar(
        select(ShopSetting.value).where(
            ShopSetting.shop_id == shop.id, ShopSetting.key == f"post_auto_{channel.id}"
        )
    )
    if not cfg:
        return
    if message.reply_markup:
        buttons = [b for row in message.reply_markup.inline_keyboard for b in row]
        if len(buttons) >= 100 or any(not b.url or b.text == cfg["title"] for b in buttons):
            return
    ctx = Post(db, bot, shop.id, channel, cfg["user"], message, False)
    prefix = "tap " if cfg.get("tap") else ""
    try:
        await track.run(ctx, f"{message.message_id} {prefix}{cfg['title']}", existing=message.reply_markup)
    except TelegramAPIError:
        return
