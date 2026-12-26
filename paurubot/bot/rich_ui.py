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
    from paurubot.bot.rich_html import paragraphs

    return paragraphs(text, any("\u0600" <= c <= "\u06ff" for c in text))


async def render(
    message: Message, edit: bool, text: str, markup: InlineKeyboardMarkup | None, options: dict[str, Any]
) -> bool:
    if not message.bot or not await enabled(message):
        return False
    payload = options.get("payload") or content(text, options)
    if edit and (message.rich_message is not None or message.text is not None):
        try:
            await message.bot.edit_message_text(
                chat_id=message.chat.id,
                message_id=message.message_id,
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
    return bool(sent)
