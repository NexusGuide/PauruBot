from paurubot.i18n import catalog

from . import Post, content, publish

RIGHT = "can_post_messages"
HELP = (
    catalog("fa")["post_send_text_and_optional_buttons"],
    catalog("en")["post_send_text_and_optional_buttons"],
)


async def run(ctx: Post, args: str) -> str:
    data = content(args, ctx.message.reply_to_message)
    mid = await publish(ctx.bot, ctx.chat, data)
    return catalog("fa" if ctx.fa else "en")["post_send_post_id"] + str(mid)
