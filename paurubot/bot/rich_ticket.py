from aiogram.types import InputRichBlockParagraph, InputRichMessage, RichTextBold


def conversation(title: str, entries: list[tuple[str, str]], rtl: bool) -> InputRichMessage:
    blocks = [InputRichBlockParagraph(text=RichTextBold(text=title))]
    for label, body in entries:
        blocks.append(InputRichBlockParagraph(text=[RichTextBold(text=label), "\n" + body]))
    return InputRichMessage(blocks=[*blocks], is_rtl=rtl)
