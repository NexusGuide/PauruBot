"""Translate a bounded subset of Telegram HTML into structured rich blocks."""

from html.parser import HTMLParser
from typing import Any

from aiogram import types as tg

INLINE = {
    "b": tg.RichTextBold,
    "strong": tg.RichTextBold,
    "i": tg.RichTextItalic,
    "em": tg.RichTextItalic,
    "u": tg.RichTextUnderline,
    "ins": tg.RichTextUnderline,
    "s": tg.RichTextStrikethrough,
    "del": tg.RichTextStrikethrough,
    "strike": tg.RichTextStrikethrough,
    "code": tg.RichTextCode,
    "tg-spoiler": tg.RichTextSpoiler,
    "mark": tg.RichTextMarked,
    "sub": tg.RichTextSubscript,
    "sup": tg.RichTextSuperscript,
}
HEADINGS = {f"h{i}" for i in range(1, 7)}


class Blocks(HTMLParser):
    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.stack: list[tuple[str, dict[str, str | None], list[Any]]] = []
        self.parts: list[Any] = []
        self.blocks: list[tg.InputRichBlockUnion] = []

    def add(self, value: Any) -> None:
        if self.stack:
            self.stack[-1][2].append(value)
        else:
            self.parts.append(value)

    def flush(self) -> None:
        if self.parts:
            if any(not isinstance(i, str) or i.strip() for i in self.parts):
                self.blocks.append(tg.InputRichBlockParagraph(text=self.parts))
            self.parts = []

    def handle_data(self, data: str) -> None:
        self.add(data)

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if tag == "br":
            self.add("\n")
            return
        if len(self.stack) >= 14:
            raise ValueError
        if tag in HEADINGS or tag in ("p", "pre", "blockquote", "ul", "ol"):
            if self.stack:
                raise ValueError
            self.flush()
        elif tag == "li":
            if not self.stack or self.stack[-1][0] not in ("ul", "ol"):
                raise ValueError
        elif tag not in INLINE and tag != "a":
            raise ValueError
        self.stack.append((tag, dict(attrs), []))

    def handle_endtag(self, tag: str) -> None:
        if tag == "br":
            return
        if not self.stack or self.stack[-1][0] != tag:
            raise ValueError
        _, attrs, parts = self.stack.pop()
        if not parts:
            return
        if tag in INLINE:
            factory: Any = INLINE[tag]
            self.add(factory(text=parts))
        elif tag == "a":
            url = attrs.get("href") or ""
            if not url.startswith(("https://", "http://", "tg://")):
                raise ValueError
            self.add(tg.RichTextUrl(text=parts, url=url))
        elif tag in HEADINGS:
            self.blocks.append(tg.InputRichBlockSectionHeading(text=parts, size=int(tag[1])))
        elif tag == "pre":
            self.blocks.append(tg.InputRichBlockPreformatted(text=parts))
        elif tag == "blockquote":
            self.blocks.append(
                tg.InputRichBlockBlockQuotation(blocks=[tg.InputRichBlockParagraph(text=parts)])
            )
        elif tag == "li":
            siblings = self.stack[-1][2]
            order = sum(isinstance(i, tg.InputRichBlockListItem) for i in siblings) + 1
            self.add(
                tg.InputRichBlockListItem(
                    blocks=[tg.InputRichBlockParagraph(text=parts)],
                    value=order if self.stack[-1][0] == "ol" else None,
                )
            )
        elif tag in ("ul", "ol"):
            items = [i for i in parts if isinstance(i, tg.InputRichBlockListItem)]
            if not items or any(
                not isinstance(i, tg.InputRichBlockListItem) and str(i).strip() for i in parts
            ):
                raise ValueError
            self.blocks.append(tg.InputRichBlockList(items=items))
        else:
            self.blocks.append(tg.InputRichBlockParagraph(text=parts))


def parse(text: str) -> list[tg.InputRichBlockUnion]:
    parser = Blocks()
    parser.feed(text)
    parser.close()
    if parser.stack:
        raise ValueError
    parser.flush()
    if not 1 <= len(parser.blocks) <= 100:
        raise ValueError
    return parser.blocks
