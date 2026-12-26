import json
from unittest.mock import AsyncMock

import httpx

from paurubot.panels.base import PanelRef, UserSpec
from paurubot.panels.drivers.sui import SuiDriver


def driver():
    http = AsyncMock()
    http.base_url = "https://panel.test"

    async def respond(method, path, **kw):
        assert kw["headers"]["Token"] == "token"
        obj = {
            "clients": [
                dict(name="aa", id=5, volume=100, expiry=0, up=12, down=7, enable=True, config={"k": "v"})
            ],
            "subPort": 8888,
            "subPath": "/sub/",
            "user": ["aa"],
        }
        return httpx.Response(200, json={"success": True, "obj": obj})

    http.request.side_effect = respond
    return SuiDriver(http, "", "token", {"inbounds": ["7"]}), http


async def test_create_sui():
    d, h = driver()
    user = await d.create_user(UserSpec("aa", 100))
    assert user.subscription_url == "https://panel.test:8888/sub/aa"
    assert user.used_bytes == 19 and user.data == {"id": 5}
    data = h.request.await_args_list[0].kwargs["data"]
    assert data["action"] == "new" and json.loads(data["data"])["inbounds"] == [7]


async def test_edit_sui():
    d, h = driver()
    await d.update_user(PanelRef("aa"), enabled=False, data_limit=0)
    c = json.loads(h.request.await_args_list[2].kwargs["data"]["data"])
    assert c["volume"] == 0 and not c["enable"] and c["config"] == {"k": "v"} and c["up"] == 12


async def test_reset_sui():
    d, h = driver()
    await d.reset_usage(PanelRef("aa"))
    c = json.loads(h.request.await_args.kwargs["data"]["data"])
    assert c["up"] == c["down"] == 0 and c["volume"] == 100


async def test_delete_sui():
    d, h = driver()
    await d.delete_user(PanelRef("aa", {"id": "5"}))
    assert h.request.await_args.kwargs["data"] == {"action": "del", "object": "clients", "data": "5"}


async def test_online_sui():
    d, _ = driver()
    users, total = await d.list_users()
    assert total == 1 and users[0].online_at is not None
    assert (await d.get_user(PanelRef("aa"))).online_at is not None
