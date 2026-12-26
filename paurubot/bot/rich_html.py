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
