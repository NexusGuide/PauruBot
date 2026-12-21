from . import Post, number

RIGHT = "can_delete_messages"
HELP = ("شماره پست و سپس DELETE برای حذف فوری", "message_id DELETE for immediate deletion")


async def run(ctx: Post, args: str) -> str:
    parts = args.split()
    if len(parts) != 2 or parts[1] != "DELETE":
        raise ValueError
    mid = number(parts[0])
    await ctx.bot.delete_message(chat_id=ctx.chat, message_id=mid)
    return ctx.tr("پست حذف شد.", "Post deleted.")
