from aiogram.types import InputRichBlockTable, InputRichMessage, RichBlockTableCell


def cell(value: str, rtl: bool, header: bool) -> RichBlockTableCell:
    return RichBlockTableCell(text=value, align="right" if rtl else "left", valign="middle", is_header=header)


def table(rows: list[list[str]], rtl: bool) -> InputRichMessage:
    cells = [
        [cell(value, rtl, i == 0) for value in (reversed(row) if rtl else row)] for i, row in enumerate(rows)
    ]
    return InputRichMessage(
        blocks=[InputRichBlockTable(cells=cells, is_bordered=True, is_striped=True, is_compact=True)],
        is_rtl=rtl,
    )
