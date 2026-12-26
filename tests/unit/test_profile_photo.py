from types import SimpleNamespace
from unittest.mock import AsyncMock

from paurubot.core import profile_photo as photos


def fake(bid):
    async def download(fid, destination):
        destination.write(b"picture")

    return SimpleNamespace(
        id=bid,
        download=download,
        get_user_profile_photos=AsyncMock(
            return_value=SimpleNamespace(photos=[[SimpleNamespace(file_id="x")]])
        ),
    )


async def test_isolation():
    photos._cache.clear()
    a, b = fake(11), fake(12)
    for _ in range(2):
        assert await photos.get(a, 1, 5) == b"picture"
    assert a.get_user_profile_photos.await_count == 1
    await photos.get(a, 2, 5)
    await photos.get(a, 1, 6)
    await photos.get(b, 1, 5)
    assert a.get_user_profile_photos.await_count == 3
    assert b.get_user_profile_photos.await_count == 1


async def test_missing():
    import asyncio

    bot = fake(909)
    bot.get_user_profile_photos.return_value.photos = []
    assert await asyncio.gather(*(photos.get(bot, 1, 8) for _ in range(10))) == [None] * 10
    assert bot.get_user_profile_photos.await_count == 1


async def test_refresh():
    bot = fake(108)
    assert await photos.get(bot, 1, 1)
    bot.get_user_profile_photos.return_value.photos = []
    assert await photos.get(bot, 1, 1, refresh=True) is None
    assert await photos.get(bot, 1, 1) is None
