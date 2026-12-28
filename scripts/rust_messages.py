"""Offline localization, table and button contracts for the native development build."""

from itertools import product
from unittest.mock import patch

from paurubot import _pauru, i18n
from paurubot.bot import button_looks, menu
from paurubot.foxima import ux


def compare(fn, *args):
    def run(native):
        with (
            patch.object(menu, "native", native),
            patch.object(i18n, "native", native),
            patch.object(ux, "native", native),
        ):
            try:
                return fn(*args)
            except ValueError as e:
                return type(e), str(e)

    a, b = run(None), run(_pauru)
    assert a == b, (fn.__name__, args, a, b)


def main():
    count = 0
    for lang in i18n.LOCALES:
        for key, text in i18n.catalog(lang).items():
            values = {k: "<sample> {name} & سلام" for k in i18n.fields(text)}
            assert _pauru.message_text(lang, key) == text
            with patch.object(i18n, "native", None):
                expected = i18n.render(text, values)
            assert _pauru.message_render(text, values) == expected, (lang, key)
            count += 1
    for t in [
        "{{{name}}}",
        "{name.__class__}",
        "{x[0]}",
        "{x:,d}",
        "{x!r}",
        "{x",
        "{missing}",
        "{0}",
        "{}",
        "{name} / {x}",
    ]:
        compare(i18n.render, t, dict(name="آزمایش", x=12345))
    for k in button_looks.label_keys():
        compare(button_looks.clean, {k: dict(style="primary", emoji_id="123456789")})
    for key, style, icon in product(
        [*menu.BUTTONS, "admin", "missing"],
        ["", "danger", "success", "bad"],
        ["", "1234", "12345", "۰۱۲۳۴", "0" * 26],
    ):
        compare(menu.validate_styles, {key: dict(style=style, emoji_id=icon)})
    for rows in [
        [],
        [[]],
        [["buy"]],
        menu.DEFAULT_LAYOUT,
        [["buy", "services"], [], ["apps"]],
        [["buy", "buy"]],
        [["missing"]],
        [[]] * 9,
    ]:
        compare(menu.validate_layout, rows)
    for url in ["", "http://test", "https://demo", "https://a b c", "https://" + ("x" * 301)]:
        compare(menu.validate_help, [dict(title=" subject ", text=" demo ", url=url)])
    for title, footer, quote in product(["", "آزمون", "<> & \"'"], ["", "footer"], [True, False]):
        rows = [dict(label="A & B", value="<demo>"), dict(value="سلام"), dict(label="نام"), {}]
        with patch.object(ux, "native", None):
            expected = (
                ux.render_table_html(rows, title=title, footer=footer, use_blockquote=quote),
                ux.render_table_plain(rows, title=title, footer=footer),
            )
        assert _pauru.message_table(ux._pairs(rows), title, footer, quote) == expected
    print(f"{count} localized templates and {len(button_looks.label_keys())} button labels passed")


if __name__ == "__main__":
    main()
