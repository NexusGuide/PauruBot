from paurubot.i18n import catalog

from . import Post, number

RIGHT = "can_edit_messages"
HELP = (
    catalog("fa")["post_pin_message_id_unpin_to_pin_silently_or_"],
    catalog("en")["post_pin_message_id_unpin_to_pin_silently_or_"],
)


async def run(ctx: Post, args: str) -> str:
    parts = args.split()
    if not parts or parts[1:] not in ([], ["unpin"]):
        raise ValueError
    mid = number(parts[0])
    if len(parts) == 2:
        await ctx.bot.unpin_chat_message(chat_id=ctx.chat, message_id=mid)
        return catalog("fa" if ctx.fa else "en")["post_pin_post_unpinned"]
    await ctx.bot.pin_chat_message(chat_id=ctx.chat, message_id=mid, disable_notification=True)
    return catalog("fa" if ctx.fa else "en")["post_pin_post_pinned"]
