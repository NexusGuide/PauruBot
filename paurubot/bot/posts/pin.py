from . import Post, number

RIGHT = "can_edit_messages"
HELP = (
    "شماره پست برای سنجاق بی‌صدا یا شماره و unpin برای برداشتن سنجاق",
    "message_id [unpin] to pin silently or unpin",
)


async def run(ctx: Post, args: str) -> str:
    parts = args.split()
    if not parts or parts[1:] not in ([], ["unpin"]):
        raise ValueError
    mid = number(parts[0])
    if len(parts) == 2:
        await ctx.bot.unpin_chat_message(chat_id=ctx.chat, message_id=mid)
        return ctx.tr("سنجاق برداشته شد.", "Post unpinned.")
    await ctx.bot.pin_chat_message(chat_id=ctx.chat, message_id=mid, disable_notification=True)
    return ctx.tr("پست سنجاق شد.", "Post pinned.")
