from paurubot.bot.rich_guide import guide_content


def test_media() -> None:
    for kind in ("photo", "video", "animation", "audio", "document"):
        blocks = guide_content("راهنما", "A & B", "file", kind, True).model_dump()["blocks"]
        assert blocks[0][kind]["media"] == "file"
        assert blocks[-1]["text"] == "A & B"


def test_voice_and_protected_content():
    from aiogram.types import Message

    from paurubot.bot.rich_guide import media_content

    src = Message.model_validate(
        dict(
            message_id=1,
            date=1,
            chat=dict(id=9, type="private"),
            voice=dict(file_id="file", file_unique_id="key", duration=3),
            caption="hello",
        )
    )
    blocks = media_content(src).model_dump()["blocks"]
    assert blocks[0]["voice_note"]["media"] == "file"
    assert len(blocks) == 2
    assert media_content(src.model_copy(update={"has_protected_content": True})) is None
