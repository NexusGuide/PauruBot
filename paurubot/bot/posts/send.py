from . import Post, content, publish

RIGHT = "can_post_messages"
HELP = ("متن و دکمه‌های اختیاری", "text and optional buttons")


async def run(ctx: Post, args: str) -> str:
    data = content(args, ctx.message.reply_to_message)
    mid = await publish(ctx.bot, ctx.chat, data)
    return ctx.tr("شناسه پست ", "Post ID ") + str(mid)
