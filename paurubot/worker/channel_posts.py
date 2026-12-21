from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.audit.log import Actor, record
from paurubot.bot.context import resolve_staff
from paurubot.bot.posts import check_access, publish
from paurubot.db.models import Shop, ShopStatus, TrustChannel
from paurubot.notifications.telegram import bot_for
from paurubot.worker.queue import Claimed
from paurubot.worker.runner import Permanent


async def deliver(session: AsyncSession, job: Claimed) -> None:
    data = job.payload
    if not job.shop_id or job.kind not in {"publish", "expire"} or job.attempts > 1:
        raise Permanent("Invalid or already attempted channel operation")
    channel = await session.scalar(
        select(TrustChannel)
        .join(Shop, Shop.id == TrustChannel.shop_id)
        .where(
            Shop.status == ShopStatus.ACTIVE,
            TrustChannel.shop_id == job.shop_id,
            TrustChannel.id == data["channel"],
            TrustChannel.is_active.is_(True),
            TrustChannel.chat_id == data["chat"],
        )
    )
    staff = await resolve_staff(session, job.shop_id, data["user"])
    if not channel or not staff or not staff.can("broadcast.send") or not staff.can("settings.write"):
        raise Permanent("Channel disabled or staff permission revoked")
    bot = await bot_for(job.shop_id)
    if not bot:
        raise Permanent("Shop bot unavailable")
    right = "can_post_messages" if job.kind == "publish" else "can_delete_messages"
    try:
        await check_access(bot, channel.chat_id, data["user"], right)
    except PermissionError as exc:
        raise Permanent("Channel rights revoked") from exc
    if job.kind == "publish":
        mid = await publish(bot, channel.chat_id, data["post"])
    else:
        mid = data["mid"]
        await bot.delete_message(channel.chat_id, mid)
    await record(
        session,
        shop_id=job.shop_id,
        actor=Actor("staff", staff.id),
        action="channel.scheduled_" + job.kind,
        entity="trust_channel",
        entity_id=channel.id,
        after={"job": job.id, "message": mid},
    )
