from unittest.mock import AsyncMock

import pytest

from paurubot.api.routes.admin.panels import read_users
from paurubot.panels import PanelError


@pytest.mark.parametrize(
    ("order", "sort"),
    [("name", "username"), ("usage", "-used_traffic"), ("expiry", "expire"), ("newest", "-created_at")],
)
async def test_order_before_pagination(order: str, sort: str) -> None:
    driver = AsyncMock()
    driver.admin_read.return_value = {"users": []}
    params = {"offset": 25, "limit": 25}
    res = await read_users(driver, params, order)
    assert not res["fallback"]
    driver.admin_read.assert_awaited_once_with(
        "users", {**params, "sort": sort, **({"status": "active"} if order == "expiry" else {})}
    )


async def test_legacy_order() -> None:
    driver = AsyncMock()
    driver.admin_read.side_effect = [PanelError("legacy", 422), []]
    assert (await read_users(driver, {"offset": 25}, "expiry"))["fallback"]
    driver.admin_read.assert_awaited_with("users", {"offset": 25, "status": "active"})
    driver.admin_read.side_effect = PanelError("offline", 503)
    with pytest.raises(PanelError):
        await read_users(driver, {}, "usage")
    assert driver.admin_read.await_count == 3
