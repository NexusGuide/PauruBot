"""Opt-in rich Telegram screens for private chats."""

from typing import Any

from aiogram.exceptions import TelegramBadRequest
from aiogram.types import InlineKeyboardMarkup, InputRichMessage, Message
from redis.exceptions import RedisError

from paurubot import kv


def preference(bot_id: int, chat_id: int) -> str:
    return f"rich-ui:{bot_id}:{chat_id}"


async def enabled(message: Message) -> bool:
    if message.chat.type != "private" or not message.bot or message.business_connection_id:
        return False
    key = preference(message.bot.id, message.chat.id)
    try:
        return key in await kv.marked([key])
    except (RedisError, RuntimeError):
        return False


def content(text: str, options: dict[str, Any]) -> InputRichMessage:
    from paurubot.bot.rich_html import paragraphs, parse

    rtl = any("\u0600" <= c <= "\u06ff" for c in text)
    try:
        return InputRichMessage(blocks=parse(text), is_rtl=rtl)
    except ValueError:
        return paragraphs(text, rtl)


async def render(
    message: Message, edit: bool, text: str, markup: InlineKeyboardMarkup | None, options: dict[str, Any]
) -> bool:
    if not message.bot or not await enabled(message):
        return False
    payload = options.get("payload") or content(text, options)
    target = message.message_id
    if edit and isinstance(target, int):
        seen = {target}
        try:
            for _ in range(12):
                key = f"replacement:{message.bot.id}:{message.chat.id}:{target}"
                raw = (await kv.marked([key])).get(key)
                if not raw or not raw.isdecimal() or len(raw) > 12 or int(raw) <= 0 or int(raw) in seen:
                    break
                target = int(raw)
                seen.add(target)
        except (RedisError, RuntimeError):
            pass
    if edit and (
        target != message.message_id or message.rich_message is not None or message.text is not None
    ):
        try:
            await message.bot.edit_message_text(
                chat_id=message.chat.id,
                message_id=target,
                rich_message=payload,
                reply_markup=markup,
                parse_mode=None,
            )
            return True
        except TelegramBadRequest as exc:
            if "not modified" in str(exc):
                return True
    try:
        sent = await message.bot.send_rich_message(
            message.chat.id, payload, reply_markup=markup, message_thread_id=message.message_thread_id
        )
    except TelegramBadRequest:
        return False
    if edit and sent.message_id != target:
        from contextlib import suppress

        from aiogram.exceptions import TelegramAPIError

        with suppress(RedisError, RuntimeError):
            await kv.mark(
                f"replacement:{message.bot.id}:{message.chat.id}:{target}",
                ttl=30 * 86400,
                value=str(sent.message_id),
            )
        if message.reply_markup:
            with suppress(TelegramAPIError):
                await message.bot.edit_message_reply_markup(
                    chat_id=message.chat.id, message_id=target, reply_markup=None
                )
    return bool(sent)
