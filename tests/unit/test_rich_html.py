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
