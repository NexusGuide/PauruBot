"""Bound per-process tenant data without extending its freshness window."""

from __future__ import annotations

import time
from collections import OrderedDict


class ShopCache[T]:
    def __init__(self, ttl: float, limit: int = 512) -> None:
        self._ttl = ttl
        self._limit = limit
        self._entries: OrderedDict[int, tuple[float, T]] = OrderedDict()

    def get(self, shop_id: int) -> T | None:
        entry = self._entries.get(shop_id)
        if entry is None:
            return None
        if entry[0] <= time.monotonic():
            del self._entries[shop_id]
            return None
        self._entries.move_to_end(shop_id)
        return entry[1]

    def put(self, shop_id: int, value: T) -> None:
        self._entries[shop_id] = (time.monotonic() + self._ttl, value)
        self._entries.move_to_end(shop_id)
        if len(self._entries) > self._limit:
            self._entries.popitem(last=False)

    def invalidate(self, shop_id: int | None = None) -> None:
        if shop_id is None:
            self._entries.clear()
        else:
            self._entries.pop(shop_id, None)
