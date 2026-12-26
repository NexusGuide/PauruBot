"""Small process-local cache. Never store a token or serve a different bot's photo."""

import asyncio
import io
import time
from collections import OrderedDict
from typing import Any

Key = tuple[int, int, int]
_cache: OrderedDict[Key, tuple[float, bytes | None]] = OrderedDict()


_locks = [asyncio.Lock() for _ in range(32)]


async def get(bot: Any, shop_id: int, user_id: int, *, refresh: bool = False) -> bytes | None:
    async with _locks[hash((shop_id, user_id)) % len(_locks)]:
        return await _fetch(bot, shop_id, user_id, refresh=refresh)


async def _fetch(bot: Any, shop_id: int, user_id: int, *, refresh: bool = False) -> bytes | None:
    bot_id = int(getattr(bot, "id", 0) or 0)
    key = (shop_id, bot_id, user_id)
    if refresh:
        _cache.pop(key, None)
    if bot_id and key in _cache:
        until, data = _cache[key]
        if until > time.monotonic():
            _cache.move_to_end(key)
            return data
        del _cache[key]
    photos = await bot.get_user_profile_photos(user_id, limit=1)
    if not photos.photos:
        if bot_id:
            _cache[key] = (time.monotonic() + 30, None)
            while len(_cache) > 64:
                _cache.popitem(last=False)
        return None
    buf = io.BytesIO()
    await bot.download(photos.photos[0][-1].file_id, destination=buf)
    data = buf.getvalue()
    if bot_id and 0 < len(data) <= 512 * 1024:
        _cache[key] = (time.monotonic() + 300, data)
        while len(_cache) > 64:
            _cache.popitem(last=False)
    return data or None
