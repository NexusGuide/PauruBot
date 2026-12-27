from aiogram.types import (
    InputMediaAnimation,
    InputMediaAudio,
    InputMediaDocument,
    InputMediaPhoto,
    InputMediaVideo,
    InputRichBlockAnimation,
    InputRichBlockAudio,
    InputRichBlockDocument,
    InputRichBlockParagraph,
    InputRichBlockPhoto,
    InputRichBlockUnion,
    InputRichBlockVideo,
    InputRichMessage,
    Message,
    RichTextBold,
)


def guide_content(title: str, body: str, file: str, kind: str, rtl: bool) -> InputRichMessage:
    block: InputRichBlockUnion
    if kind == "voice":
        from aiogram.types import InputMediaVoiceNote, InputRichBlockVoiceNote

        block = InputRichBlockVoiceNote(voice_note=InputMediaVoiceNote(media=file, parse_mode=None))
    elif kind == "video":
        block = InputRichBlockVideo(video=InputMediaVideo(media=file, parse_mode=None))
    elif kind == "document":
        block = InputRichBlockDocument(document=InputMediaDocument(media=file, parse_mode=None))
    elif kind == "animation":
        block = InputRichBlockAnimation(animation=InputMediaAnimation(media=file, parse_mode=None))
    elif kind == "audio":
        block = InputRichBlockAudio(audio=InputMediaAudio(media=file, parse_mode=None))
    else:
        block = InputRichBlockPhoto(photo=InputMediaPhoto(media=file, parse_mode=None))
    data = InputRichMessage(blocks=[block], is_rtl=rtl)
    if data.blocks:
        if title:
            data.blocks.append(InputRichBlockParagraph(text=RichTextBold(text=title)))
        if body:
            data.blocks.append(InputRichBlockParagraph(text=body))
    return data


def media_content(message: Message) -> InputRichMessage | None:
    from paurubot.bot.rich_ui import content

    if message.has_protected_content or message.has_media_spoiler:
        return None
    for kind in ("animation", "voice", "video", "audio", "document", "photo"):
        media = message.photo[-1] if kind == "photo" and message.photo else getattr(message, kind, None)
        if not media:
            continue
        body = message.caption or ""
        result = guide_content("", "", media.file_id, kind, any("\u0600" <= c <= "\u06ff" for c in body))
        if result.blocks and body:
            result.blocks.extend(
                content(message.html_text, {}).blocks or [InputRichBlockParagraph(text=body)]
            )
        return result
    return None
