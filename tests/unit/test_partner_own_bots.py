"""Unit tests for PauruBot 0.1.3: Partner Own-Bots, Auto-Admin Panels, Floor Pricing, Commission & Switch-Shop."""

from __future__ import annotations

from types import SimpleNamespace

from paurubot.core.partner_bots import (
    PartnerBotError,
    calculate_floor_price,
    calculate_partner_share,
    clamp_partner_trial,
    effective_floor_rates,
    filter_allowed_groups,
    sanitize_allowed_gateways,
    validate_group_selection,
    validate_partner_extra_prices,
    validate_partner_plan_price,
)


def _cfg(**overrides):
    defaults = dict(
        commission_mode="percent",
        commission_percent=25,
        min_price_per_gb=2000,
        min_price_per_day=500,
        allow_unlimited_gb=False,
        min_unlimited_gb_price=150_000,
        allow_unlimited_days=False,
        min_unlimited_days_price=80_000,
        allowed_gateways=["tonpay", "zarinpal"],
        allow_trials=False,
        trial_max_gb=1,
        trial_max_days=1,
        trial_max_daily=5,
        allow_discounts=False,
        max_active_services=100,
        daily_gb_cap=500,
        hold_sales=False,
    )
    defaults.update(overrides)
    return SimpleNamespace(**defaults)


def _binding(**overrides):
    defaults = dict(
        min_price_per_gb_override=None,
        min_price_per_day_override=None,
        allowed_group_ids=["1", "3"],
        is_active=True,
    )
    defaults.update(overrides)
    return SimpleNamespace(**defaults)


def test_gateway_sanitization_blocks_card() -> None:
    res = sanitize_allowed_gateways(["TonPay", "card", "CARD", "zarinpal", "tonpay"])
    assert res == ["tonpay", "zarinpal"]


def test_gateway_overrides_keep_only_credentials_of_allowed_gateways() -> None:
    from paurubot.core.partner_bots import sanitize_gateway_overrides

    clean = sanitize_gateway_overrides(
        ["tonpay", "zarinpal"],
        {
            "tonpay": {"tonpay_api_key": "  secret  ", "bot_enabled": "true"},
            "zarinpal": {"zarinpal_merchant": "merchant"},
            "card": {"card_accounts": "[]"},
            "plisio": {"plisio_api_key": "not-allowed"},
        },
    )
    assert clean == {
        "tonpay": {"tonpay_api_key": "secret"},
        "zarinpal": {"zarinpal_merchant": "merchant"},
    }


def test_floor_pricing_default_and_per_panel_override() -> None:
    cfg = _cfg(min_price_per_gb=2000, min_price_per_day=500)
    assert effective_floor_rates(cfg, None) == (2000, 500)
    assert calculate_floor_price(cfg, None, data_gb=50, days=30) == 115_000

    vip = _binding(min_price_per_gb_override=3000)
    assert calculate_floor_price(cfg, vip, data_gb=50, days=30) == 165_000

    try:
        validate_partner_plan_price(cfg, vip, data_gb=50, days=30, price=150_000)
        raise AssertionError("Expected PartnerBotError for below-floor price")
    except PartnerBotError as exc:
        assert exc.key == "partner_price_below_floor"
        assert exc.detail["floor"] == 165_000

    assert validate_partner_plan_price(cfg, vip, data_gb=50, days=30, price=180_000) == 165_000


def test_unlimited_gb_and_days_rules() -> None:
    cfg = _cfg(allow_unlimited_gb=False, allow_unlimited_days=False)
    try:
        calculate_floor_price(cfg, None, data_gb=0, days=30)
        raise AssertionError("Unlimited GB should be forbidden")
    except PartnerBotError as exc:
        assert exc.key == "partner_unlimited_gb_forbidden"

    cfg_allowed = _cfg(
        allow_unlimited_gb=True,
        min_unlimited_gb_price=200_000,
        allow_unlimited_days=True,
        min_unlimited_days_price=100_000,
    )
    assert calculate_floor_price(cfg_allowed, None, data_gb=0, days=30) == 215_000
    assert calculate_floor_price(cfg_allowed, None, data_gb=0, days=0) == 300_000


def test_extra_prices_and_trial_caps_prevent_bypass() -> None:
    cfg = _cfg(min_price_per_gb=2000, min_price_per_day=500, allow_trials=False)
    try:
        validate_partner_extra_prices(cfg, extra_gb_price=1000)
        raise AssertionError("Cheap extra GB should be blocked")
    except PartnerBotError as exc:
        assert exc.key == "partner_extra_gb_below_floor"

    validate_partner_extra_prices(cfg, extra_gb_price=2500, extra_day_price=600)

    assert clamp_partner_trial(cfg, enabled=True, gb=10, days=5, daily_quota=50) == {
        "enabled": False,
        "gb": 0,
        "days": 0,
        "daily_quota": 0,
    }
    cfg_trials = _cfg(allow_trials=True, trial_max_gb=2, trial_max_days=3, trial_max_daily=10)
    assert clamp_partner_trial(cfg_trials, enabled=True, gb=50, days=30, daily_quota=999) == {
        "enabled": True,
        "gb": 2,
        "days": 3,
        "daily_quota": 10,
    }


def test_pasarguard_group_allowlist_enforcement() -> None:
    all_groups = [
        {"id": "1", "title": "Germany VIP"},
        {"id": "2", "title": "Admin Internal"},
        {"id": "3", "title": "Netherlands"},
    ]
    filtered = filter_allowed_groups(all_groups, ["1", "3"])
    assert [g["id"] for g in filtered] == ["1", "3"]

    assert validate_group_selection([], ["1", "3"]) == ["1", "3"]
    assert validate_group_selection(["1"], ["1", "3"]) == ["1"]
    try:
        validate_group_selection(["2"], ["1", "3"])
        raise AssertionError("Group 2 must be rejected")
    except PartnerBotError as exc:
        assert exc.key == "partner_group_not_allowed"


def test_both_commission_modes_percent_and_markup() -> None:
    assert (
        calculate_partner_share(
            sale_amount=200_000, floor_cost=115_000, mode="percent", commission_percent=25
        )
        == 50_000
    )
    assert (
        calculate_partner_share(sale_amount=200_000, floor_cost=115_000, mode="markup", commission_percent=25)
        == 85_000
    )
    assert (
        calculate_partner_share(sale_amount=100_000, floor_cost=120_000, mode="markup", commission_percent=0)
        == 0
    )


def test_child_features_defaults_overrides_and_hard_locks():
    from types import SimpleNamespace

    from paurubot.core import child_features as cf

    # Global defaults: disable trials & wheel, enable miniapp & broadcasts
    defaults = {**cf.CATALOG_DEFAULTS, "trials": False, "wheel": False, "miniapp": True, "broadcasts": True}

    # Bot A inherits defaults cleanly
    eff_a = cf.resolve_effective(defaults, {})
    assert eff_a["trials"] is False
    assert eff_a["wheel"] is False
    assert eff_a["miniapp"] is True
    assert eff_a["card_payments"] is True

    # Bot B overrides: explicitly enables trials & wheel, disables miniapp & broadcasts
    overrides_b = {"trials": True, "wheel": True, "miniapp": False, "broadcasts": False}
    eff_b = cf.resolve_effective(defaults, overrides_b)
    assert eff_b["trials"] is True
    assert eff_b["wheel"] is True
    assert eff_b["miniapp"] is False
    assert eff_b["broadcasts"] is False

    # Partner shop hard-locks card_payments OFF even if default & override try to enable it
    partner_shop = SimpleNamespace(own_mode="partner_panels")
    locks = cf.hard_locks_for_shop(partner_shop)
    assert "card_payments" in locks
    eff_partner = cf.resolve_effective(defaults, {"card_payments": True}, hard_locks=locks)
    assert eff_partner["card_payments"] is False


def test_child_features_runtime_settings_and_permission_enforcement():
    from paurubot.core import child_features as cf

    eff = {
        **cf.CATALOG_DEFAULTS,
        "trials": False,
        "discounts": False,
        "referral": False,
        "miniapp": False,
        "online_gateways": False,
        "card_payments": False,
        "broadcasts": False,
        "tickets": False,
        "texts_and_menu": False,
        "manual_plans": False,
    }
    raw_settings = {
        "trial_enabled": True,
        "discounts_enabled": True,
        "referral_enabled": True,
        "miniapp_enabled": True,
        "forced_miniapp_mode": True,
        "tonpay_enabled": True,
        "zarinpal_enabled": True,
        "card_enabled": True,
    }
    applied = cf.apply_to_settings(dict(raw_settings), eff)
    assert applied["trial_enabled"] is False
    assert applied["discounts_enabled"] is False
    assert applied["referral_enabled"] is False
    assert applied["miniapp_enabled"] is False
    assert applied["forced_miniapp_mode"] is False
    assert applied["tonpay_enabled"] is False
    assert applied["zarinpal_enabled"] is False
    assert applied["card_enabled"] is False

    locked = cf.locked_setting_keys(eff)
    assert {
        "trial_enabled",
        "discounts_enabled",
        "miniapp_enabled",
        "tonpay_enabled",
        "card_enabled",
    } <= locked

    base_perms = frozenset(
        {
            "dashboard.view",
            "customers.read",
            "broadcast.send",
            "tickets.read",
            "tickets.reply",
            "texts.write",
            "catalog.write",
            "discounts.write",
        }
    )
    filtered = cf.filter_permissions(base_perms, eff)
    assert "dashboard.view" in filtered
    assert "customers.read" in filtered
    assert "broadcast.send" not in filtered
    assert "tickets.read" not in filtered
    assert "tickets.reply" not in filtered
    assert "texts.write" not in filtered
    assert "catalog.write" not in filtered
    assert "discounts.write" not in filtered


def test_tiered_monthly_and_separate_renewal_commission():
    from types import SimpleNamespace

    from paurubot.core.partner_bots import resolve_commission_percent

    cfg = SimpleNamespace(
        commission_percent=20,
        renewal_commission_percent=12,
        commission_tiers=[
            {"min_sales": 0, "percent": 20},
            {"min_sales": 20_000_000, "percent": 25},
            {"min_sales": 50_000_000, "percent": 30},
        ],
    )
    assert resolve_commission_percent(cfg, order_kind="purchase", monthly_gross_sales=5_000_000) == 20
    assert resolve_commission_percent(cfg, order_kind="purchase", monthly_gross_sales=25_000_000) == 25
    assert resolve_commission_percent(cfg, order_kind="purchase", monthly_gross_sales=60_000_000) == 30
    # Renewals use separate renewal_commission_percent when set
    assert resolve_commission_percent(cfg, order_kind="renew", monthly_gross_sales=60_000_000) == 12


def test_starter_plan_floor_safe_pricing():
    from paurubot.core.partner_network import compute_starter_price

    # Floor 55,000 + 20% = 66,000 (exact 1000 multiple)
    assert compute_starter_price(55_000, 50_000, 20) == 66_000
    # Floor 55,500 + 0% -> rounds UP to 56,000 so it never dips below floor
    assert compute_starter_price(55_500, 50_000, 0) == 56_000


def test_trial_to_paid_ratio_guard_and_watermark():
    from paurubot.core.partner_network import append_watermark, evaluate_trial_ratio

    # 15 trials (< min 20): do not pause
    pause, ratio = evaluate_trial_ratio(
        trials_count=15, paid_orders_count=0, min_trials=20, max_trials_per_sale=15
    )
    assert pause is False
    # 25 trials with 1 paid order (25 > 1*15): pause!
    pause2, ratio2 = evaluate_trial_ratio(
        trials_count=25, paid_orders_count=1, min_trials=20, max_trials_per_sale=15
    )
    assert pause2 is True and ratio2 == 25.0
    # 25 trials with 3 paid orders (25 <= 3*15=45): healthy
    pause3, _ = evaluate_trial_ratio(
        trials_count=25, paid_orders_count=3, min_trials=20, max_trials_per_sale=15
    )
    assert pause3 is False

    # Watermark appended unless removed (VIP feature unlocked)
    assert append_watermark("سلام", "قدرت‌گرفته از ما", removed=False) == "سلام\n\nقدرت‌گرفته از ما"
    assert append_watermark("سلام", "قدرت‌گرفته از ما", removed=True) == "سلام"


def test_approval_first_partner_onboarding_blocks_unapproved_token():
    import asyncio
    from types import SimpleNamespace

    from paurubot.core.partner_network import NetworkError, complete_partner_application

    pending_app = SimpleNamespace(status="pending", parent_shop_id=1, customer_id=2)
    rejected_app = SimpleNamespace(status="rejected", parent_shop_id=1, customer_id=2)

    for bad_app in (pending_app, rejected_app):
        raised = False
        try:
            asyncio.run(
                complete_partner_application(None, bad_app, token="123456:ABCDEF", verify_token=False)
            )
        except NetworkError as exc:
            assert exc.key == "application_not_approved"
            raised = True
        assert raised
