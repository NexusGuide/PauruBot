from paurubot.i18n import catalog

from . import Post, number

RIGHT = "can_delete_messages"
HELP = (
    catalog("fa")["post_delete_message_id_delete_for_immediate_dele"],
    catalog("en")["post_delete_message_id_delete_for_immediate_dele"],
)


async def run(ctx: Post, args: str) -> str:
    parts = args.split()
    if len(parts) != 2 or parts[1] != "DELETE":
        raise ValueError
    mid = number(parts[0])
    await ctx.bot.delete_message(chat_id=ctx.chat, message_id=mid)
    return catalog("fa" if ctx.fa else "en")["post_delete_post_deleted"]
