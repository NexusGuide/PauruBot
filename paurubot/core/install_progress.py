"""Live progress of creating a child bot, shared with the UI through Redis.

The creation call is synchronous, so the browser cannot see how far it got. Each phase writes a
small JSON record here; the admin and the Mini App poll it and draw the checklist while the
request is still running. Every helper swallows Redis errors: a missing progress record must
never make a bot creation fail.
"""

from __future__ import annotations

import json
from typing import Any

from paurubot import kv

STEPS: tuple[str, ...] = ("token", "shop", "panels", "plans", "webhook")
_KEY = "install:{}"
_TTL = 3600


def _percent(steps: dict[str, str]) -> int:
    done = sum(1 for state in steps.values() if state == "done")
    return int(done * 100 / max(1, len(steps)))


async def _read(install_id: str) -> dict[str, Any] | None:
    try:
        raw = await kv.get_redis().get(_KEY.format(install_id))
    except Exception:
        return None
    if not raw:
        return None
    try:
        data = json.loads(raw)
    except ValueError:
        return None
    return data if isinstance(data, dict) else None


async def _write(install_id: str, data: dict[str, Any]) -> None:
    try:
        await kv.get_redis().set(_KEY.format(install_id), json.dumps(data), ex=_TTL)
    except Exception:
        pass


async def start(install_id: str, *, owner: str) -> None:
    await _write(
        install_id,
        {
            "id": install_id,
            "owner": owner,
            "status": "running",
            "steps": {key: "pending" for key in STEPS},
            "percent": 0,
            "error": None,
            "shop_id": None,
            "bot_username": None,
        },
    )


async def step(install_id: str | None, key: str, state: str = "done") -> None:
    if not install_id:
        return
    data = await _read(install_id)
    if data is None:
        return
    steps = data.setdefault("steps", {})
    if key in steps:
        steps[key] = state
    data["percent"] = _percent(steps)
    await _write(install_id, data)


async def finish(install_id: str | None, *, shop_id: int, bot_username: str | None) -> None:
    if not install_id:
        return
    data = await _read(install_id)
    if data is None:
        return
    data["steps"] = {key: "done" for key in STEPS}
    data["percent"] = 100
    data["status"] = "done"
    data["shop_id"] = shop_id
    data["bot_username"] = bot_username
    await _write(install_id, data)


async def fail(install_id: str | None, message: str) -> None:
    if not install_id:
        return
    data = await _read(install_id)
    if data is None:
        return
    data["status"] = "failed"
    data["error"] = str(message)[:300]
    await _write(install_id, data)


async def get(install_id: str) -> dict[str, Any] | None:
    return await _read(install_id)
