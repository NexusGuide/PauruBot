from paurubot.bot.rich_html import paragraphs


def test_blocks() -> None:
    data = paragraphs("<b>تست &amp; ۱</b>\n\n<code>42</code>", True)
    assert data.blocks and len(data.blocks) == 2
    assert "تست & ۱" in data.model_dump_json()
    for html in ["<a href='x'>link</a>", "<b>oops"]:
        assert paragraphs(html, False).html == html


def test_underline() -> None:
    from aiogram import types

    data = paragraphs("<b><u>سلام</u></b>", True)
    assert data.blocks and data.is_rtl
    assert data.blocks[0].text[0].text == types.RichTextUnderline(text="سلام")
    data = paragraphs("<b><ins>سلام</ins></b>", True)
    assert data.blocks and data.is_rtl
    assert data.blocks[0].text[0].text == types.RichTextUnderline(text="سلام")


def test_strike() -> None:
    from aiogram import types

    data = paragraphs("<b><s>سلام</s></b>", True)
    assert data.blocks and data.is_rtl
    assert data.blocks[0].text[0].text == types.RichTextStrikethrough(text="سلام")
    data = paragraphs("<b><strike>سلام</strike></b>", True)
    assert data.blocks and data.is_rtl
    assert data.blocks[0].text[0].text == types.RichTextStrikethrough(text="سلام")
    data = paragraphs("<b><del>سلام</del></b>", True)
    assert data.blocks and data.is_rtl
    assert data.blocks[0].text[0].text == types.RichTextStrikethrough(text="سلام")


def test_spoiler() -> None:
    from aiogram import types

    data = paragraphs("<b><tg-spoiler>سلام</tg-spoiler></b>", True)
    assert data.blocks and data.is_rtl
    assert data.blocks[0].text[0].text == types.RichTextSpoiler(text="سلام")
    assert paragraphs('<span class="tg-spoiler">راز</span>', True).blocks
    assert paragraphs("<span>plain</span>", False).html


def test_highlight() -> None:
    from aiogram import types

    data = paragraphs("<b><mark>سلام</mark></b>", True)
    assert data.blocks and data.is_rtl
    assert data.blocks[0].text[0].text == types.RichTextMarked(text="سلام")


def test_indices() -> None:
    from aiogram import types

    data = paragraphs("<b><sub>سلام</sub></b>", True)
    assert data.blocks and data.is_rtl
    assert data.blocks[0].text[0].text == types.RichTextSubscript(text="سلام")
    data = paragraphs("<b><sup>سلام</sup></b>", True)
    assert data.blocks and data.is_rtl
    assert data.blocks[0].text[0].text == types.RichTextSuperscript(text="سلام")


def test_breaks() -> None:
    data = paragraphs("الف<br>ب<br/>ج", True)
    assert data.blocks and "".join(data.blocks[0].text) == "الف\nب\nج"
    assert paragraphs("<br x>bad", False).html


def test_links() -> None:
    data = paragraphs('<a href="https://example.org/?a=1&amp;b=2"><b>پیوند</b></a>', True)
    assert data.blocks and data.blocks[0].text[0].url == "https://example.org/?a=1&b=2"
    assert data.blocks[0].text[0].text.text == "پیوند"
    assert paragraphs('<a href="tg://user?id=1">user</a>', False).html


def test_emoji() -> None:
    data = paragraphs('<tg-emoji emoji-id="1234">🔥</tg-emoji>', True)
    assert data.blocks and data.blocks[0].text[0].custom_emoji_id == "1234"
    assert data.blocks[0].text[0].alternative_text == "🔥"
    assert paragraphs('<tg-emoji emoji-id="bad">🔥</tg-emoji>', False).html


def test_quotes() -> None:
    from aiogram.types import InputRichBlockBlockQuotation, InputRichBlockExpandableBlockQuotation

    msg = paragraphs("<blockquote><i>اول</i></blockquote>\n\n<blockquote expandable>دوم</blockquote>", True)
    assert msg.blocks and isinstance(msg.blocks[0], InputRichBlockBlockQuotation)
    assert isinstance(msg.blocks[1], InputRichBlockExpandableBlockQuotation)
    assert paragraphs("<blockquote>ناقص", True).html


def test_pre() -> None:
    from aiogram.types import InputRichBlockPreformatted

    data = paragraphs("<pre><code>  one\n  &lt;two&gt;</code></pre>", False)
    assert data.blocks and isinstance(data.blocks[0], InputRichBlockPreformatted)
    assert data.blocks[0].text == "  one\n  <two>"
    assert paragraphs("<pre><b>x</b></pre>", False).html
