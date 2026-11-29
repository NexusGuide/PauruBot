"""Per-panel dynamic pricing (Foxima parity): FX-indexed plan prices and duration tariffs.

The stored plan price stays the base; every customer-facing number goes through these helpers so
the buy screen, the Mini App and the order itself always agree.
"""

from __future__ import annotations

from typing import Any

from paurubot.foxima import pricing as fx


def fx_base_price(cfg: dict[str, Any], plan: Any) -> int:
    """The plan's price after its panel's FX rule, or the stored price when the rule is off."""
    price = int(getattr(plan, "price", 0) or 0)
    panel_id = getattr(plan, "panel_id", None)
    rules = cfg.get("panel_fx_pricing") or {}
    rule = rules.get(str(panel_id)) if panel_id is not None and isinstance(rules, dict) else None
    if not isinstance(rule, dict) or not rule.get("enabled"):
        return price
    try:
        quote = fx.resolve_fx_price(
            price,
            panel_fx_config=rule,
            usdt_rate_toman=int(cfg.get("usdt_rate") or 0),
            round_step=int(rule.get("round_step") or 1000),
        )
    except (ArithmeticError, TypeError, ValueError):
        return price  # a malformed admin entry must never block the price
    return quote.final_toman


def custom_duration_price(cfg: dict[str, Any], *, days: int, gb: int, tier: str = "f") -> int | None:
    """The per-panel duration tariff when the shop set one, else None (base pricing applies)."""
    panel_id = cfg.get("custom_panel_id")
    rules = cfg.get("panel_custom_durations") or {}
    panel_rules = rules.get(str(panel_id)) if panel_id is not None else None
    price = fx.resolve_custom_duration_price(
        panel_rules,
        days=days,
        tier=tier,
        gb=gb,
        gb_price=int(cfg.get("custom_gb_price") or 0),
    )
    if price is None:
        return None
    return price
