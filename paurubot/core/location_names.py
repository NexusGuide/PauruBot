from collections.abc import Mapping
from typing import Any


def display(title: str, cfg: Mapping[str, Any] | None) -> str:
    if not cfg or cfg.get("location_show_prefix", True):
        return title
    prefixes = str(cfg.get("location_prefixes") or "").split(",")
    for prefix in sorted((p.strip() for p in prefixes), key=len, reverse=True):
        if prefix and title.startswith(prefix):
            return title[len(prefix) :].strip() or title
    return title
