from paurubot.bot.rich_table import table


def test_order() -> None:
    data = [["نوع", "زمان"], ["خرید", "۱۲"]]
    for rtl in (True, False):
        rows = table(data, rtl).model_dump()["blocks"][0]["cells"]
        assert rows[0][0]["is_header"]
        assert rows[1][0]["text"].strip("\u2066\u2067\u2069") == ("۱۲" if rtl else "خرید")
    assert data[0][0] == "نوع"


def test_mixed() -> None:
    from paurubot.bot.rich_table import cell

    for value, right in [("۱۲۳", False), ("A-1", False), ("خرید", True)]:
        result = cell(value, True, False)
        assert result.align == ("right" if right else "left")
        assert str(result.text).endswith("\u2069")
