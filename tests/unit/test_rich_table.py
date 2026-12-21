from paurubot.bot.rich_table import table


def test_order() -> None:
    data = [["نوع", "زمان"], ["خرید", "۱۲"]]
    for rtl in (True, False):
        rows = table(data, rtl).model_dump()["blocks"][0]["cells"]
        assert rows[0][0]["is_header"]
        assert rows[1][0]["text"] == ("۱۲" if rtl else "خرید")
    assert data[0][0] == "نوع"
