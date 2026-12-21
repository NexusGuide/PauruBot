from sqlalchemy import select

from paurubot.db.models import Job, JobStatus
from paurubot.worker.queue import cancel_queued

from . import Post, number

RIGHT = "can_post_messages"
HELP = ("list برای فهرست یا cancel و شماره کار", "list | cancel job_id")


async def run(ctx: Post, args: str) -> str:
    query = select(Job).where(
        Job.shop_id == ctx.shop,
        Job.queue == "channel_posts",
        Job.kind.in_(["publish", "expire"]),
        Job.status == JobStatus.QUEUED,
        Job.payload["channel"].as_string() == str(ctx.channel.id),
        Job.payload["chat"].as_string() == str(ctx.chat),
        Job.payload["user"].as_string() == str(ctx.user),
    )
    if args.strip() in ("", "list"):
        rows = await ctx.db.scalars(query.order_by(Job.run_at, Job.id).limit(30))
        lines = []
        for row in rows:
            summary = str(row.payload.get("mid") or row.payload.get("post", {}).get("text") or "media")[
                :60
            ].replace("\n", " ")
            lines.append(f"{row.id} · {row.run_at:%Y-%m-%d %H:%M} UTC · {row.kind} · {summary}")
        return "\n".join(lines) or ctx.tr("کار منتظری ندارید.", "No queued operations.")
    verb, _, key = args.partition(" ")
    if verb != "cancel":
        raise ValueError
    job = await ctx.db.scalar(query.where(Job.id == number(key)).with_for_update(skip_locked=True))
    if not job or not await cancel_queued(ctx.db, job.id):
        return ctx.tr("کار در صف شما نیست یا اجرا شروع شده.", "Not in your queue or already running.")
    return ctx.tr("کار لغو شد.", "Operation canceled.")
