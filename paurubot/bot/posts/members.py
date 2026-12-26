"""Count distinct channel members attributed to a dedicated post invite."""

import hashlib

from aiogram.types import ChatMemberUpdated
from sqlalchemy import distinct, func, select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.audit.log import Actor, record
from paurubot.db.models import AuditLog, Shop, TrustChannel
from paurubot.i18n import catalog

from . import Post, number

RIGHT = "can_invite_users"
HELP = (catalog("fa")["post_members0"], catalog("en")["post_members0"])


def digest(url: str) -> str:
    return hashlib.sha256(url.encode()).hexdigest()


async def run(ctx: Post, args: str) -> str:
    raw, _, mode = args.strip().partition(" ")
    mid = number(raw)
    if mode == "stats":
        count = await ctx.db.scalar(
            select(func.count(distinct(AuditLog.actor_id))).where(
                AuditLog.shop_id == ctx.shop,
                AuditLog.entity_id == ctx.channel.id,
                AuditLog.action == "post.join",
                AuditLog.after["mid"].as_string() == str(mid),
            )
        )
        return ctx.tr(catalog("fa")["post_members1"], catalog("en")["post_members1"]) + f" · {count}"
    if mode != "link":
        raise ValueError
    invite = await ctx.bot.create_chat_invite_link(ctx.chat, name=f"post-{mid}")
    await record(
        ctx.db,
        shop_id=ctx.shop,
        actor=Actor("telegram", ctx.user),
        action="post.invite",
        entity="trust_channel",
        entity_id=ctx.channel.id,
        after={"digest": digest(invite.invite_link), "mid": mid},
    )
    return invite.invite_link


async def joined(db: AsyncSession, shop: Shop, event: ChatMemberUpdated) -> None:
    person = event.new_chat_member.user
    if (
        person.is_bot
        or not event.invite_link
        or event.old_chat_member.status not in ("left", "kicked")
        or event.new_chat_member.status != "member"
    ):
        return
    link = await db.scalar(
        select(AuditLog)
        .join(TrustChannel, TrustChannel.id == AuditLog.entity_id)
        .where(
            AuditLog.shop_id == shop.id,
            TrustChannel.shop_id == shop.id,
            TrustChannel.chat_id == event.chat.id,
            TrustChannel.is_active.is_(True),
            AuditLog.action == "post.invite",
            AuditLog.after["digest"].as_string() == digest(event.invite_link.invite_link),
        )
        .limit(1)
    )
    if link and link.after:
        await record(
            db,
            shop_id=shop.id,
            actor=Actor("telegram", person.id),
            action="post.join",
            entity="trust_channel",
            entity_id=link.entity_id,
            after={"mid": link.after["mid"]},
        )
