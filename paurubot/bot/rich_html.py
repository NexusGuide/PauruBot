from html import unescape
from html.parser import HTMLParser
from urllib.parse import urlsplit

from aiogram.types import (
    InputRichBlockBlockQuotation,
    InputRichBlockExpandableBlockQuotation,
    InputRichBlockParagraph,
    InputRichBlockPreformatted,
    InputRichBlockUnion,
    InputRichMessage,
    RichTextBold,
    RichTextCode,
    RichTextCustomEmoji,
    RichTextItalic,
    RichTextMarked,
    RichTextSpoiler,
    RichTextStrikethrough,
    RichTextSubscript,
    RichTextSuperscript,
    RichTextUnderline,
    RichTextUnion,
    RichTextUrl,
)

STYLES = {
    "sub": RichTextSubscript,
    "sup": RichTextSuperscript,
    "mark": RichTextMarked,
    "tg-spoiler": RichTextSpoiler,
    "s": RichTextStrikethrough,
    "strike": RichTextStrikethrough,
    "del": RichTextStrikethrough,
    "u": RichTextUnderline,
    "ins": RichTextUnderline,
    "b": RichTextBold,
    "strong": RichTextBold,
    "em": RichTextItalic,
    "i": RichTextItalic,
    "code": RichTextCode,
}


class Paragraphs(HTMLParser):
    def __init__(self) -> None:
        super().__init__()
        self.parts: list[RichTextUnion] = []
        self.tags: list[str] = []
        self.url = ""
        self.emoji_id = ""
        self.emoji_seen = False

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if "tg-emoji" in self.tags:
            raise ValueError
        if tag == "tg-emoji" and len(attrs) == 1 and attrs[0][0] == "emoji-id":
            value = attrs[0][1] or ""
            if not value.isascii() or not value.isdecimal() or len(self.tags) >= 8:
                raise ValueError
            self.emoji_id = value
            self.emoji_seen = False
            self.tags.append(tag)
            return
        if tag == "a" and len(attrs) == 1 and attrs[0][0] == "href":
            url = attrs[0][1] or ""
            link = urlsplit(url)
            if (
                "a" in self.tags
                or len(self.tags) >= 8
                or link.scheme not in {"http", "https"}
                or not link.hostname
                or any(ch.isspace() for ch in url)
            ):
                raise ValueError
            self.url = url
            self.tags.append(tag)
            return
        if tag == "br" and not attrs:
            self.handle_data("\n")
            return
        if tag == "span" and attrs == [("class", "tg-spoiler")]:
            self.handle_starttag("tg-spoiler", [])
            self.tags[-1] = "span"
            return
        if attrs or tag not in STYLES or len(self.tags) >= 8:
            raise ValueError
        self.tags.append(tag)

    def handle_startendtag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if tag != "br":
            raise ValueError
        self.handle_starttag(tag, attrs)

    def handle_endtag(self, tag: str) -> None:
        if tag == "tg-emoji" and not self.emoji_seen:
            raise ValueError
        if not self.tags or self.tags.pop() != tag:
            raise ValueError

    def handle_data(self, data: str) -> None:
        part: RichTextUnion = data
        for tag in reversed(self.tags):
            if tag == "tg-emoji":
                if self.emoji_seen:
                    raise ValueError
                self.emoji_seen = True
                part = RichTextCustomEmoji(custom_emoji_id=self.emoji_id, alternative_text=data)
                continue
            if tag == "a":
                part = RichTextUrl(url=self.url, text=part)
                continue
            part = STYLES["tg-spoiler" if tag == "span" else tag](text=part)
        self.parts.append(part)


def paragraphs(text: str, rtl: bool) -> InputRichMessage:
    blocks: list[InputRichBlockUnion] = []
    try:
        for line in text.split("\n\n"):
            if line.startswith("<pre>") and line.endswith("</pre>"):
                raw = line[5:-6]
                if raw.startswith("<code>") and raw.endswith("</code>"):
                    raw = raw[6:-7]
                if not raw or "<" in raw:
                    raise ValueError
                blocks.append(InputRichBlockPreformatted(text=unescape(raw)))
                continue
            quote = line.startswith("<blockquote>") and line.endswith("</blockquote>")
            expandable = line.startswith("<blockquote expandable>") and line.endswith("</blockquote>")
            if quote or expandable:
                line = line.split(">", 1)[1].removesuffix("</blockquote>")
            parser = Paragraphs()
            parser.feed(line)
            parser.close()
            if parser.tags or not parser.parts or "<!" in line or "<?" in line:
                raise ValueError
            paragraph = InputRichBlockParagraph(text=parser.parts)
            if quote:
                blocks.append(InputRichBlockBlockQuotation(blocks=[paragraph]))
            elif expandable:
                blocks.append(InputRichBlockExpandableBlockQuotation(text=parser.parts))
            else:
                blocks.append(paragraph)
    except (ValueError, AssertionError):
        return InputRichMessage(html=text, is_rtl=rtl)
    return InputRichMessage(blocks=[*blocks], is_rtl=rtl)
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
