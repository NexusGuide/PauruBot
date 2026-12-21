from sqlalchemy import select

from paurubot.db.base import utcnow
from paurubot.db.models import Job, JobStatus
from paurubot.i18n import catalog

from . import Post, content, number, publish

RIGHT = "can_post_messages"
HELP = (
    catalog("fa")["post_draft_save_text_list_preview_publish_remov"],
    catalog("en")["post_draft_save_text_list_preview_publish_remov"],
)


async def run(ctx: Post, args: str) -> str:
    action, _, rest = args.partition(" ")
    if action == "save":
        data = content(rest, ctx.message.reply_to_message)
        draft = Job(
            shop_id=ctx.shop,
            queue="post_drafts",
            kind="draft",
            status=JobStatus.DRAFT,
            payload={"chat": ctx.chat, "user": ctx.user, "data": data},
        )
        ctx.db.add(draft)
        await ctx.db.flush()
        return catalog("fa" if ctx.fa else "en")["post_draft_draft_id"] + str(draft.id)
    query = select(Job).where(
        Job.shop_id == ctx.shop,
        Job.queue == "post_drafts",
        Job.status == JobStatus.DRAFT,
        Job.payload["chat"].as_string() == str(ctx.chat),
        Job.payload["user"].as_string() == str(ctx.user),
    )
    if action == "list":
        rows = await ctx.db.scalars(query.order_by(Job.id.desc()).limit(25))
        return (
            "\n".join(
                f"{r.id} · {r.payload['data']['media']} · {r.payload['data']['text'][:70]}" for r in rows
            )
            or catalog("fa" if ctx.fa else "en")["post_draft_no_drafts"]
        )
    if action not in {"preview", "publish", "remove"}:
        raise ValueError
    row = await ctx.db.scalar(query.where(Job.id == number(rest)).with_for_update())
    if row is None:
        raise ValueError
    if action == "preview":
        await publish(ctx.bot, ctx.user, row.payload["data"])
        return catalog("fa" if ctx.fa else "en")["post_draft_private_preview_only"]
    if action == "remove":
        await ctx.db.delete(row)
        return catalog("fa" if ctx.fa else "en")["post_draft_draft_removed"]
    mid = await publish(ctx.bot, ctx.chat, row.payload["data"])
    row.status = JobStatus.DONE
    row.finished_at = utcnow()
    return catalog("fa" if ctx.fa else "en")["post_draft_post_id"] + str(mid)
