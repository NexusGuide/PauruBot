from paurubot.i18n import catalog

from . import Post, markup, number, split_buttons

RIGHT = "can_edit_messages"
HELP = (
    catalog("fa")["post_buttons_message_id_then_button_lines_or_remo"],
    catalog("en")["post_buttons_message_id_then_button_lines_or_remo"],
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
    return catalog("fa" if ctx.fa else "en")["post_buttons_post_buttons_updated"]
