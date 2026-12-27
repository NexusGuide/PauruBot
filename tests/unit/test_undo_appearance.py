from tests.security.test_admin_api import env, http, login  # noqa: F401


async def test_roundtrip(http, env):  # type: ignore[no-untyped-def]  # noqa: F811
    owner = await login(http, "u_owner")
    p = "/api/admin/settings/"
    before = (await owner.call("GET", p + "export")).json()
    body = {
        "format": "paurubot-settings",
        "settings": {"menu_mode": "inline", "min_topup": 40000},
        "texts": [{"key": "welcome", "locale": "fa", "value": "سلام"}],
    }
    assert (await owner.call("POST", p + "import", body)).status_code == 200
    assert (await owner.call("POST", p + "undo-appearance", {})).status_code == 200
    after = (await owner.call("GET", p + "export")).json()
    assert after["settings"]["menu_mode"] == before["settings"]["menu_mode"]
    assert after["settings"]["min_topup"] == 40000
    assert after["texts"] == before["texts"]
    assert (await owner.call("POST", p + "undo-appearance", {})).status_code == 404
