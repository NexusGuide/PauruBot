"""Dynamic USD/USDT per-panel pricing, custom duration tariffs, bulk pricing, and targeted discounts."""

from __future__ import annotations

from dataclasses import dataclass
from decimal import ROUND_HALF_UP, Decimal
from typing import Any

from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.models import Plan


@dataclass(slots=True, frozen=True)
class FxPriceQuote:
    base_toman: int
    usd_equivalent: Decimal
    usdt_rate: int
    multiplier: Decimal
    final_toman: int
    dynamic_applied: bool


def resolve_fx_price(
    base_toman: int,
    *,
    panel_fx_config: dict[str, Any] | None,
    usdt_rate_toman: int,
    round_step: int = 1000,
) -> FxPriceQuote:
    """Compute live USDT-indexed price for a panel without mutating stored base prices."""
    cfg = panel_fx_config or {}
    enabled = bool(cfg.get("enabled"))
    if not enabled or usdt_rate_toman <= 0 or base_toman <= 0:
        return FxPriceQuote(base_toman, Decimal("0"), usdt_rate_toman, Decimal("1"), base_toman, False)
    base_rate = int(cfg.get("base_usdt_rate") or 0)
    multiplier = Decimal(str(cfg.get("multiplier") or "1"))
    if multiplier <= 0:
        multiplier = Decimal("1")
    usd_override = cfg.get("usd_price")
    if usd_override is not None and Decimal(str(usd_override)) > 0:
        usd_val = Decimal(str(usd_override))
    elif base_rate > 0:
        usd_val = (Decimal(base_toman) / Decimal(base_rate)).quantize(
            Decimal("0.0001"), rounding=ROUND_HALF_UP
        )
    else:
        return FxPriceQuote(base_toman, Decimal("0"), usdt_rate_toman, multiplier, base_toman, False)
    raw = usd_val * Decimal(usdt_rate_toman) * multiplier
    step = max(1, int(cfg.get("round_step") or round_step))
    rounded = int((raw / Decimal(step)).quantize(Decimal("1"), rounding=ROUND_HALF_UP)) * step
    return FxPriceQuote(
        base_toman=base_toman,
        usd_equivalent=usd_val,
        usdt_rate=usdt_rate_toman,
        multiplier=multiplier,
        final_toman=max(0, rounded),
        dynamic_applied=True,
    )


def resolve_custom_duration_price(
    panel_durations: dict[str, Any] | None,
    *,
    days: int,
    tier: str = "f",
    gb: int = 0,
    gb_price: int = 0,
) -> int | None:
    """Resolve custom-duration tariff for a panel and audience tier ('f'=customer, 'n'=L1, 'n2'=L2)."""
    if not isinstance(panel_durations, dict) or days <= 0:
        return None
    tier_key = tier if tier in {"f", "n", "n2"} else "f"
    tier_cfg = panel_durations.get(tier_key) or panel_durations.get("f") or {}
    tariffs = tier_cfg.get("tariffs") if isinstance(tier_cfg, dict) else {}
    if not isinstance(tariffs, dict):
        return None
    raw = tariffs.get(str(days))
    if raw is None:
        return None
    try:
        base = int(Decimal(str(raw)).to_integral_value(rounding=ROUND_HALF_UP))
    except (ArithmeticError, ValueError):
        return None
    if base < 0:
        return None
    return base + max(0, int(gb)) * max(0, int(gb_price))


def preview_bulk_price(
    old_price: int,
    *,
    mode: str,
    delta: float,
    round_step: int = 1000,
) -> int:
    """Compute a new integer price for bulk percent or fixed adjustments."""
    if mode == "percent":
        raw = Decimal(old_price) * (Decimal("100") + Decimal(str(delta))) / Decimal("100")
    elif mode == "fixed":
        raw = Decimal(old_price) + Decimal(str(delta))
    else:
        raise ValueError("mode must be 'percent' or 'fixed'")
    step = max(1, int(round_step))
    adjusted = int((raw / Decimal(step)).quantize(Decimal("1"), rounding=ROUND_HALF_UP)) * step
    return max(0, adjusted)


async def apply_bulk_price_change(
    session: AsyncSession,
    shop_id: int,
    *,
    mode: str,
    delta: float,
    panel_id: int | None = None,
    category_id: int | None = None,
    round_step: int = 1000,
    dry_run: bool = True,
) -> list[dict[str, Any]]:
    """Preview or apply bulk percentage/fixed price adjustments to matching shop plans."""
    stmt = select(Plan).where(Plan.shop_id == shop_id)
    if panel_id is not None:
        stmt = stmt.where(Plan.panel_id == panel_id)
    if category_id is not None:
        stmt = stmt.where(Plan.category_id == category_id)
    rows = list((await session.execute(stmt)).scalars().all())
    changes: list[dict[str, Any]] = []
    for plan in rows:
        old_price = int(plan.price)
        new_price = preview_bulk_price(old_price, mode=mode, delta=delta, round_step=round_step)
        changes.append(
            {
                "plan_id": plan.id,
                "title": plan.title,
                "old_price": old_price,
                "new_price": new_price,
                "delta": new_price - old_price,
            }
        )
        if not dry_run:
            plan.price = new_price
    if not dry_run:
        await session.flush()
    return changes


def discount_matches_target(
    rule: dict[str, Any],
    *,
    panel_id: int | None = None,
    plan_id: int | None = None,
    category_id: int | None = None,
    customer_id: int | None = None,
    is_first_purchase: bool = False,
    section: str = "buy",
    agent_tier: str = "f",
) -> tuple[bool, str]:
    """Validate Foxima-style granular discount targeting constraints."""
    if rule.get("panel_id") and int(rule["panel_id"]) != panel_id:
        return False, "panel_mismatch"
    if rule.get("plan_id") and int(rule["plan_id"]) != plan_id:
        return False, "plan_mismatch"
    if rule.get("category_id") and int(rule["category_id"]) != category_id:
        return False, "category_mismatch"
    if rule.get("target_customer_id") and int(rule["target_customer_id"]) != customer_id:
        return False, "customer_mismatch"
    if rule.get("first_buy_only") and not is_first_purchase:
        return False, "first_purchase_only"
    allowed_section = str(rule.get("section") or "all").lower()
    if allowed_section not in {"all", ""} and allowed_section != section.lower():
        return False, "section_mismatch"
    allowed_agent = str(rule.get("agent_tier") or "all").lower()
    if allowed_agent not in {"all", ""} and allowed_agent != agent_tier.lower():
        return False, "agent_tier_mismatch"
    return True, "ok"
