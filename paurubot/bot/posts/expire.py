from datetime import timedelta

from paurubot.db.base import utcnow
from paurubot.i18n import catalog
from paurubot.worker.queue import enqueue

from . import Post, number

RIGHT = "can_delete_messages"
HELP = (
    catalog("fa")["post_expire_message_id_minutes_1_2879_delete"],
    catalog("en")["post_expire_message_id_minutes_1_2879_delete"],
)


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
        return catalog("fa" if ctx.fa else "en")["post_expire_already_queued"]
    return catalog("fa" if ctx.fa else "en")["post_expire_deletion_job_subject_to_telegram_age"] + str(job_id)
