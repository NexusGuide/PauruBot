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
    RichTextBold,
)


def guide_content(title: str, body: str, file: str, kind: str, rtl: bool) -> InputRichMessage:
    block: InputRichBlockUnion
    if kind == "video":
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
