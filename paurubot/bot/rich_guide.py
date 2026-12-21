from aiogram.types import (
    InputMediaPhoto,
    InputMediaVideo,
    InputRichBlockParagraph,
    InputRichBlockPhoto,
    InputRichBlockVideo,
    InputRichMessage,
    RichTextBold,
)


def guide_content(title: str, body: str, file: str, kind: str, rtl: bool) -> InputRichMessage:
    data = InputRichMessage(
        blocks=[
            InputRichBlockVideo(video=InputMediaVideo(media=file, parse_mode=None))
            if kind == "video"
            else InputRichBlockPhoto(photo=InputMediaPhoto(media=file, parse_mode=None))
        ],
        is_rtl=rtl,
    )
    if data.blocks:
        if title:
            data.blocks.append(InputRichBlockParagraph(text=RichTextBold(text=title)))
        if body:
            data.blocks.append(InputRichBlockParagraph(text=body))
    return data
