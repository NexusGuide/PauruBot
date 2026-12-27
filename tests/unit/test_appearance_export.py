from paurubot.api.routes.admin.system import appearance_settings
from paurubot.core.settings import defaults


def test_export_whitelist() -> None:
    cfg = defaults()
    cfg.update(
        {
            "menu_layout": [["buy", "services"]],
            "button_looks": {"buy": {"style": "success"}},
            "start_media": {"file_id": "local"},
        }
    )
    out = appearance_settings(cfg)
    assert out["menu_layout"] == cfg["menu_layout"]
    assert out["button_looks"] == cfg["button_looks"]
    assert "premium_emojis" in out
    assert "start_media" not in out and "trial_enabled" not in out
