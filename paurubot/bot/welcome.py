"""Optional decorations for private starts. Telegram may restrict effects or reactions."""

from typing import Any

from aiogram.types import Message, MessageEntity, ReactionTypeEmoji

EFFECTS = {
    "🔥": "5104841245755180586",
    "👍": "5107584321108051014",
    "👎": "5104858069142078462",
    "❤️": "5159385139981059251",
    "🎉": "5046509860389126442",
    "💩": "5046589136895476101",
}


REACTIONS = (*EFFECTS, "😍", "👏", "😁", "🤩", "💯", "⚡")


def emoji_media(message: Message) -> dict[str, str] | None:
    sticker = message.sticker
    if sticker and sticker.custom_emoji_id and sticker.emoji:
        return {"type": "custom_emoji", "text": sticker.emoji, "id": sticker.custom_emoji_id}
    text = message.text or ""
    for entity in message.entities or []:
        if entity.custom_emoji_id and entity.extract_from(text) == text:
            return {"type": "custom_emoji", "text": text, "id": entity.custom_emoji_id}
    if (
        text
        and len(text) <= 16
        and all(0x1F000 <= ord(c) <= 0x1FAFF or 0x2600 <= ord(c) <= 0x27BF or c in "‍️" for c in text)
        and text[0] not in "‍️"
    ):
        return {"type": "emoji", "text": text}
    return None


async def send_emoji(message: Message, media: dict[str, Any]) -> None:
    text = media["text"]
    entities = []
    if media["type"] == "custom_emoji":
        entities.append(
            MessageEntity(
                type="custom_emoji",
                offset=0,
                length=len(text.encode("utf-16-le")) // 2,
                custom_emoji_id=media["id"],
            )
        )
    await message.answer(text, parse_mode=None, entities=entities)


async def react(message: Message, emoji: str, *, big: bool = True) -> None:
    if emoji and message.chat.type == "private":
        try:
            await message.react([ReactionTypeEmoji(emoji=emoji)], is_big=big)
        except Exception:
            # Decoration is optional even when Telegram denies it.
            return
