from paurubot.i18n import catalog

from . import Post, markup, number, split_buttons

RIGHT = "can_edit_messages"
HELP = (
    catalog("fa")["post_edit_message_id_text_caption_new_content_"],
    catalog("en")["post_edit_message_id_text_caption_new_content_"],
)


async def run(ctx: Post, args: str) -> str:
    parts = args.split(maxsplit=2)
    if len(parts) != 3 or parts[1] not in ("text", "caption"):
        raise ValueError
    mid = number(parts[0])
    body, buttons = split_buttons(parts[2])
    caption = parts[1] == "caption"
    if not body or len(body) > (1024 if caption else 4096):
        raise ValueError
    if caption:
        await ctx.bot.edit_message_caption(
            chat_id=ctx.chat, message_id=mid, caption=body, parse_mode=None, reply_markup=markup(buttons)
        )
    else:
        await ctx.bot.edit_message_text(
            body, chat_id=ctx.chat, message_id=mid, parse_mode=None, reply_markup=markup(buttons)
        )
    return catalog("fa" if ctx.fa else "en")["post_edit_post_edited"]
