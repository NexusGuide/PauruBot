from aiogram.types import InputRichBlockTable, InputRichMessage, RichBlockTableCell


def cell(value: str, rtl: bool, header: bool) -> RichBlockTableCell:
    from unicodedata import bidirectional

    direction = next((bidirectional(c) for c in value if bidirectional(c) in {"L", "R", "AL"}), None)
    right = direction in {"R", "AL"} if direction else rtl and not any(c.isdecimal() for c in value)
    return RichBlockTableCell(
        text=("\u2067" if right else "\u2066") + value + "\u2069",
        align="right" if right else "left",
        valign="middle",
        is_header=header,
    )


def table(rows: list[list[str]], rtl: bool) -> InputRichMessage:
    cells = [
        [cell(value, rtl, i == 0) for value in (reversed(row) if rtl else row)] for i, row in enumerate(rows)
    ]
    return InputRichMessage(
        blocks=[InputRichBlockTable(cells=cells, is_bordered=True, is_striped=True, is_compact=True)],
        is_rtl=rtl,
    )
