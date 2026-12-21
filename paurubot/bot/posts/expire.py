from datetime import timedelta

from paurubot.db.base import utcnow
from paurubot.worker.queue import enqueue

from . import Post, number

RIGHT = "can_delete_messages"
HELP = ("شماره پست، دقیقه تا حذف (۱ تا ۲۸۷۹) و DELETE", "message_id minutes (1–2879) DELETE")


async def run(ctx: Post, args: str) -> str:
    parts = args.split()
    if len(parts) != 3 or parts[2] != "DELETE":
        raise ValueError
    mid, delay = number(parts[0]), number(parts[1])
    if delay >= 2880:
        raise ValueError
    job_id = await enqueue(
        ctx.db,
        "channel_posts",
        "expire",
        {"channel": ctx.channel.id, "chat": ctx.chat, "user": ctx.user, "mid": mid},
        shop_id=ctx.shop,
        run_at=utcnow() + timedelta(minutes=delay),
        max_attempts=1,
        dedupe_key=f"expire:{ctx.shop}:{ctx.user}:{ctx.message.message_id}",
    )
    if job_id is None:
        return ctx.tr("قبلاً ثبت شده.", "Already queued.")
    return ctx.tr(
        "شماره حذف زمان‌دار، مشروط به محدودیت سنی تلگرام ", "Deletion job, subject to Telegram age limits "
    ) + str(job_id)
