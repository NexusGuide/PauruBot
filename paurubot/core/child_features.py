"""Parent-controlled feature toggles (global defaults + per-bot overrides) for child bots.

Every child bot (reseller bot, own-panel bot, or partner bot) inherits the main shop's
`child_bot_default_features` profile and may have explicit per-bot overrides stored in
`child_bot_features` on the child shop row (`ShopSetting`).

Enforcement happens in three layers so child owners cannot bypass parent locks:
1. Runtime settings override in `paurubot.core.settings._inherit()` — forces disabled
   feature keys OFF on every read across the bot, Mini App, order engine, and payments.
2. RBAC permission stripping in `paurubot.api.deps` / `auth` — removes staff permissions
   for disabled admin modules (broadcasts, tickets, texts/menu, manual plans, wallet adjust,
   customer ban, reports) for child-bot staff (while parent admins entering via shop switch
   keep full management control).
3. Direct guards in `settings.write`, `webapp_own`, `tickets`, `gifts`, `forced_join`,
   and `partner_bots` payment gateways.
"""

from __future__ import annotations

import json
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from sqlalchemy import select, tuple_
from sqlalchemy.dialects.postgresql import insert
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.models import Shop, ShopSetting

ONLINE_GATEWAY_SETTINGS: tuple[str, ...] = (
    "zarinpal_enabled",
    "stars_enabled",
    "nowpayments_enabled",
    "plisio_enabled",
    "zibal_enabled",
    "aqayepardakht_enabled",
    "tetra98_enabled",
    "variza_enabled",
    "bbc_enabled",
    "cardpay_enabled",
    "abangateway_enabled",
    "blupal_enabled",
    "tronado_enabled",
    "cubepay_enabled",
    "tonpay_enabled",
    "tonpay_custom_enabled",
    "atlaspay_enabled",
    "crypto_enabled",
    "rialit_enabled",
    "tetraminator_enabled",
    "crypto_manual_hash_enabled",
)


@dataclass(frozen=True, slots=True)
class FeatureSpec:
    key: str
    group: str  # sales | payments | growth | management
    default: bool
    title_fa: str
    title_en: str
    desc_fa: str
    desc_en: str
    setting_off: dict[str, Any]
    stripped_permissions: tuple[str, ...] = ()


_CATALOG_PATH = Path(__file__).with_name("child_features_catalog.json")
# Labels live in JSON (data, not code) so Persian never enters a Python module; the panel
# renders both languages from `catalog_payload()`.
_DATA: dict[str, Any] = json.loads(_CATALOG_PATH.read_text(encoding="utf-8"))

FEATURE_CATALOG: tuple[FeatureSpec, ...] = tuple(
    FeatureSpec(
        key=item["key"],
        group=item["group"],
        default=bool(item["default"]),
        title_fa=item["title_fa"],
        title_en=item["title_en"],
        desc_fa=item["desc_fa"],
        desc_en=item["desc_en"],
        setting_off=dict(item.get("setting_off") or {}),
        stripped_permissions=tuple(item.get("stripped_permissions") or ()),
    )
    for item in _DATA["features"]
)

FEATURE_MAP: dict[str, FeatureSpec] = {spec.key: spec for spec in FEATURE_CATALOG}
CATALOG_DEFAULTS: dict[str, bool] = {spec.key: spec.default for spec in FEATURE_CATALOG}

# Reverse map: setting_key -> feature_key (used to block child staff from toggling locked settings)
SETTING_TO_FEATURE: dict[str, str] = {}
for _spec in FEATURE_CATALOG:
    for _setting_key in _spec.setting_off:
        SETTING_TO_FEATURE[_setting_key] = _spec.key

GROUPS: tuple[dict[str, str], ...] = tuple(_DATA["groups"])


def hard_locks_for_shop(shop: Shop | None) -> dict[str, str]:
    """Non-overridable safety locks per shop type (e.g. partner bots can never use card receipts)."""
    if shop is None:
        return {}
    locks: dict[str, str] = {}
    if getattr(shop, "own_mode", None) == "partner_panels":
        locks["card_payments"] = "partner_card_always_locked"
    return locks


def catalog_payload() -> list[dict[str, Any]]:
    return [
        {
            "key": spec.key,
            "group": spec.group,
            "default": spec.default,
            "title_fa": spec.title_fa,
            "title_en": spec.title_en,
            "desc_fa": spec.desc_fa,
            "desc_en": spec.desc_en,
        }
        for spec in FEATURE_CATALOG
    ]


async def _raw_setting(session: AsyncSession, shop_id: int, key: str) -> dict[str, Any]:
    val = await session.scalar(
        select(ShopSetting.value).where(ShopSetting.shop_id == shop_id, ShopSetting.key == key)
    )
    return val if isinstance(val, dict) else {}


async def _upsert_setting(session: AsyncSession, shop_id: int, key: str, value: dict[str, Any]) -> None:
    stmt = (
        insert(ShopSetting)
        .values(shop_id=shop_id, key=key, value=value)
        .on_conflict_do_update(
            index_elements=[ShopSetting.shop_id, ShopSetting.key],
            set_={"value": value},
        )
    )
    await session.execute(stmt)


async def load_defaults(session: AsyncSession, parent_shop_id: int) -> dict[str, bool]:
    """Parent shop's global default feature profile for all child bots."""
    raw = await _raw_setting(session, parent_shop_id, "child_bot_default_features")
    out = dict(CATALOG_DEFAULTS)
    for k, v in raw.items():
        if k in FEATURE_MAP and isinstance(v, bool):
            out[k] = v
    return out


async def save_defaults(
    session: AsyncSession, parent_shop_id: int, values: dict[str, bool]
) -> dict[str, bool]:
    current = await load_defaults(session, parent_shop_id)
    for k, v in values.items():
        if k not in FEATURE_MAP:
            raise ValueError(f"unknown_feature:{k}")
        if not isinstance(v, bool):
            raise ValueError(f"invalid_feature_value:{k}")
        current[k] = v
    await _upsert_setting(session, parent_shop_id, "child_bot_default_features", current)
    from paurubot.core import settings as shop_settings

    shop_settings.invalidate(None)
    return current


async def load_overrides(session: AsyncSession, child_shop_id: int) -> dict[str, bool]:
    """Explicit per-bot overrides (only keys differing from or pinned over defaults)."""
    raw = await _raw_setting(session, child_shop_id, "child_bot_features")
    return {k: v for k, v in raw.items() if k in FEATURE_MAP and isinstance(v, bool)}


async def save_overrides(
    session: AsyncSession, child_shop_id: int, patch: dict[str, bool | None]
) -> dict[str, bool]:
    """Save per-bot overrides. Passing None for a key removes the override (inherits default)."""
    current = await load_overrides(session, child_shop_id)
    for k, v in patch.items():
        if k not in FEATURE_MAP:
            raise ValueError(f"unknown_feature:{k}")
        if v is None:
            current.pop(k, None)
        elif isinstance(v, bool):
            current[k] = v
        else:
            raise ValueError(f"invalid_feature_value:{k}")
    await _upsert_setting(session, child_shop_id, "child_bot_features", current)
    from paurubot.core import settings as shop_settings

    shop_settings.invalidate(child_shop_id)
    return current


async def reset_overrides(session: AsyncSession, child_shop_id: int) -> dict[str, bool]:
    await _upsert_setting(session, child_shop_id, "child_bot_features", {})
    from paurubot.core import settings as shop_settings

    shop_settings.invalidate(child_shop_id)
    return {}


def resolve_effective(
    defaults: dict[str, bool],
    overrides: dict[str, bool],
    *,
    hard_locks: dict[str, str] | None = None,
) -> dict[str, bool]:
    effective = dict(CATALOG_DEFAULTS)
    for k, v in defaults.items():
        if k in FEATURE_MAP:
            effective[k] = bool(v)
    for k, v in overrides.items():
        if k in FEATURE_MAP:
            effective[k] = bool(v)
    for k in hard_locks or {}:
        if k in FEATURE_MAP:
            effective[k] = False
    return effective


async def effective_for_shop(session: AsyncSession, shop: Shop | None) -> dict[str, bool]:
    """Resolved feature map for a shop. Main shops (parent_id=None) always have all features ON."""
    if shop is None or shop.parent_id is None:
        return {spec.key: True for spec in FEATURE_CATALOG}
    parent_key = "child_bot_default_features"
    child_key = "child_bot_features"
    rows = await session.execute(
        select(ShopSetting.key, ShopSetting.value).where(
            tuple_(ShopSetting.shop_id, ShopSetting.key).in_(
                [(shop.parent_id, parent_key), (shop.id, child_key)]
            )
        )
    )
    values = {
        key: {k: v for k, v in raw.items() if isinstance(v, bool)}
        for key, raw in rows
        if isinstance(raw, dict)
    }
    defaults = values.get(parent_key, {})
    overrides = values.get(child_key, {})
    return resolve_effective(defaults, overrides, hard_locks=hard_locks_for_shop(shop))


async def effective_for_shop_id(session: AsyncSession, shop_id: int) -> dict[str, bool]:
    shop = await session.get(Shop, shop_id)
    return await effective_for_shop(session, shop)


async def is_enabled(session: AsyncSession, shop_id: int, feature_key: str) -> bool:
    if feature_key not in FEATURE_MAP:
        return True
    shop = await session.get(Shop, shop_id)
    if shop is None or shop.parent_id is None:
        return True
    eff = await effective_for_shop(session, shop)
    return bool(eff.get(feature_key, True))


def apply_to_settings(data: dict[str, Any], features: dict[str, bool]) -> dict[str, Any]:
    """Force runtime ShopSetting keys OFF for every disabled child-bot feature."""
    for spec in FEATURE_CATALOG:
        if not features.get(spec.key, True):
            for setting_key, off_val in spec.setting_off.items():
                data[setting_key] = off_val
    return data


async def apply_to_settings_for_shop(
    session: AsyncSession, shop: Shop, data: dict[str, Any]
) -> dict[str, Any]:
    if shop.parent_id is None:
        return data
    features = await effective_for_shop(session, shop)
    return apply_to_settings(data, features)


def filter_permissions(perms: frozenset[str], features: dict[str, bool]) -> frozenset[str]:
    """Strip staff permissions belonging to disabled features for child-shop staff."""
    stripped: set[str] = set()
    for spec in FEATURE_CATALOG:
        if not features.get(spec.key, True):
            stripped.update(spec.stripped_permissions)
    return perms - stripped


def locked_setting_keys(features: dict[str, bool]) -> set[str]:
    """Settings keys a child-shop staff member may NOT enable because parent locked the feature OFF."""
    locked: set[str] = set()
    for spec in FEATURE_CATALOG:
        if not features.get(spec.key, True):
            locked.update(spec.setting_off.keys())
    return locked
