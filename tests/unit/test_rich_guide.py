from paurubot.bot.rich_guide import guide_content


def test_media() -> None:
    for kind in ("photo", "video", "animation", "audio", "document"):
        blocks = guide_content("راهنما", "A & B", "file", kind, True).model_dump()["blocks"]
        assert blocks[0][kind]["media"] == "file"
        assert blocks[-1]["text"] == "A & B"
