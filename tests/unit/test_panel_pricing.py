"""Per-panel FX prices and duration tariffs reach the displayed and charged price."""

from __future__ import annotations

from types import SimpleNamespace

from paurubot.core.panel_pricing import custom_duration_price, fx_base_price


def _plan(price: int = 100_000, panel_id: int | None = 3) -> SimpleNamespace:
    return SimpleNamespace(price=price, panel_id=panel_id)


def test_fx_rule_reshapes_the_price_and_off_keeps_the_base() -> None:
    cfg = {
        "usdt_rate": 60_000,
        "panel_fx_pricing": {"3": {"enabled": True, "usd_price": 2.0, "multiplier": 1.05}},
    }
    assert fx_base_price(cfg, _plan()) == 126_000
    assert fx_base_price({**cfg, "panel_fx_pricing": {}}, _plan()) == 100_000
    assert fx_base_price(cfg, _plan(panel_id=None)) == 100_000
    assert fx_base_price({**cfg, "usdt_rate": 0}, _plan()) == 100_000


def test_custom_duration_tariff_replaces_the_day_rate() -> None:
    cfg = {
        "custom_panel_id": 7,
        "custom_gb_price": 2_000,
        "panel_custom_durations": {
            "7": {"f": {"tariffs": {"30": 40_000, "90": 100_000}}},
        },
    }
    assert custom_duration_price(cfg, days=30, gb=10) == 60_000
    assert custom_duration_price(cfg, days=45, gb=10) is None
    assert custom_duration_price({**cfg, "panel_custom_durations": {}}, days=30, gb=10) is None
