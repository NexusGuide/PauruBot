from paurubot.bot.rich_ticket import conversation


def test_ticket() -> None:
    blocks = conversation("عنوان", [("پشتیبان", "<b>literal</b>")], True).model_dump()["blocks"]
    assert len(blocks) == 2
    assert blocks[1]["text"][1] == "\n<b>literal</b>"
