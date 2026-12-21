from datetime import timedelta

from paurubot.db.base import utcnow
from paurubot.worker.queue import enqueue

from . import Post, content, number

RIGHT = "can_post_messages"
HELP = ("تعداد دقیقه تا انتشار (۱ تا ۴۳۲۰۰) و متن", "minutes from now (1–43200) and content")


async def run(ctx: Post, args: str) -> str:
    delay, _, rest = args.partition(" ")
    minutes = number(delay)
    if minutes > 43200:
        raise ValueError
    post = content(rest, ctx.message.reply_to_message)
    job_id = await enqueue(
        ctx.db,
        "channel_posts",
        "publish",
        {"channel": ctx.channel.id, "chat": ctx.chat, "user": ctx.user, "post": post},
        shop_id=ctx.shop,
        run_at=utcnow() + timedelta(minutes=minutes),
        max_attempts=1,
        dedupe_key=f"post:{ctx.shop}:{ctx.user}:{ctx.message.message_id}",
    )
    if job_id is None:
        return ctx.tr("قبلاً ثبت شده.", "Already queued.")
    return ctx.tr("شماره انتشار زمان‌دار ", "Publication job ") + str(job_id)
