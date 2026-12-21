from . import Post, markup, number, split_buttons

RIGHT = "can_edit_messages"
HELP = (
    "شماره پست و سطرهای دکمه یا remove برای پاک کردن همهٔ دکمه‌ها",
    "message_id then button lines, or remove to clear all buttons",
)


async def run(ctx: Post, args: str) -> str:
    parts = args.split(maxsplit=1)
    if len(parts) != 2:
        raise ValueError
    mid = number(parts[0])
    body, buttons = split_buttons(parts[1])
    if not ((body == "remove" and not buttons) or (not body and buttons)):
        raise ValueError
    await ctx.bot.edit_message_reply_markup(chat_id=ctx.chat, message_id=mid, reply_markup=markup(buttons))
    return ctx.tr("دکمه‌های پست به‌روز شدند.", "Post buttons updated.")
