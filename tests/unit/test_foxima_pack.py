"""Unit tests for the Foxima Full-Parity Extension Pack (all 8 categories)."""

from __future__ import annotations

import pathlib
import tempfile
from datetime import UTC, datetime, timedelta

from paurubot.foxima.panel_extras import (
    filter_active_inbounds,
    parse_panel_extras,
    resolve_limits,
    xui_xray_transition,
)
from paurubot.foxima.pricing import (
    discount_matches_target,
    preview_bulk_price,
    resolve_custom_duration_price,
    resolve_fx_price,
)
from paurubot.foxima.security import (
    AntiSpamTracker,
    list_log_files,
    mask_log_text,
    normalize_card,
    read_masked_logs,
    resolve_panel_proxy,
    resolve_telegram_proxy,
    validate_proxy_url,
)
from paurubot.foxima.services_ext import (
    evaluate_reservation_trigger,
    render_config_file,
)
from paurubot.foxima.ux import (
    default_account_layout,
    normalize_account_layout,
    render_table_html,
    render_table_plain,
)
from paurubot.payments.providers.foxima_gateways import (
    cashback_allowed_for_target,
    evaluate_crypto_tolerance,
    extract_tx_hash,
    ip_allowed,
)


def test_cat1_panel_extras_and_xui_monitor() -> None:
    extras = parse_panel_extras(
        {"inbound_deactive": ["2", 5], "subvip_enabled": True, "hwid_limit_separate": True},
        {"on_hold_test": True, "symbolic_limit_enabled": True, "symbolic_limit_users": 1},
    )
    assert extras.subvip_enabled is True
    assert extras.on_hold_test is True
    assert extras.inbound_deactive == ("2", "5")

    limits = resolve_limits(plan_ip_limit=4, plan_hwid_limit=2, plan_symbolic_users=1, extras=extras)
    assert limits["ip_limit"] == 4
    assert limits["hwid_limit"] == 2

    active = filter_active_inbounds([{"id": 1}, {"id": 2}, {"id": 3}, {"id": 5}], extras)
    assert [i["id"] for i in active] == [1, 3]

    assert xui_xray_transition(True, False) == "stopped"
    assert xui_xray_transition(False, True) == "restored"
    assert xui_xray_transition(True, True) is None


def test_cat2_gateways_ip_hash_tolerance_and_cashback() -> None:
    assert ip_allowed("185.10.20.5", ["185.10.20.0/24"]) is True
    assert ip_allowed("192.168.1.5", ["185.10.20.0/24"]) is False
    assert ip_allowed("1.2.3.4", []) is True

    tx_raw = "a" * 64
    assert extract_tx_hash(tx_raw)[1] == tx_raw
    assert extract_tx_hash(f"https://tronscan.org/#/transaction/{tx_raw}") == ("tron", tx_raw)
    ton_hash = "b" * 44
    assert extract_tx_hash(f"https://tonviewer.com/transaction/{ton_hash}") == ("ton", ton_hash)
    assert extract_tx_hash("invalid-short") == (None, None)

    ok_exact = evaluate_crypto_tolerance(10_000_000, 10_000_000)
    assert ok_exact.ok is True
    assert ok_exact.verdict == "exact"

    ok_under = evaluate_crypto_tolerance(10_000_000, 9_920_000, underpay_tolerance_pct=1.0)
    assert ok_under.ok is True

    bad_under = evaluate_crypto_tolerance(10_000_000, 9_500_000, underpay_tolerance_pct=1.0)
    assert bad_under.ok is False

    ok_ir = evaluate_crypto_tolerance(
        10_000_000,
        9_800_000,
        underpay_tolerance_pct=0.5,
        iranian_exchange=True,
        iranian_tolerance_pct=3.0,
        iranian_threshold_units=5_000_000,
    )
    assert ok_ir.ok is True

    assert cashback_allowed_for_target("all", is_reseller=False) is True
    assert cashback_allowed_for_target("resellers", is_reseller=False) is False
    assert cashback_allowed_for_target("resellers", is_reseller=True) is True
    assert cashback_allowed_for_target("users", is_reseller=True) is False


def test_cat3_fx_pricing_custom_duration_bulk_and_discounts() -> None:
    quote = resolve_fx_price(
        100_000,
        panel_fx_config={"enabled": True, "usd_price": 2.0, "multiplier": 1.05},
        usdt_rate_toman=60_000,
        round_step=1_000,
    )
    assert quote.dynamic_applied is True
    assert quote.final_toman == 126_000

    dur_price = resolve_custom_duration_price(
        {
            "f": {"tariffs": {"30": 40_000}},
            "n": {"tariffs": {"30": 35_000}},
            "n2": {"tariffs": {"30": 30_000}},
        },
        days=30,
        tier="n2",
        gb=20,
        gb_price=2_000,
    )
    assert dur_price == 70_000

    assert preview_bulk_price(100_000, mode="percent", delta=15, round_step=1_000) == 115_000
    assert preview_bulk_price(100_000, mode="fixed", delta=-25_000, round_step=1_000) == 75_000

    rule = {"panel_id": 1, "first_buy_only": True, "section": "buy"}
    assert discount_matches_target(
        rule,
        panel_id=1,
        plan_id=10,
        category_id=None,
        customer_id=99,
        is_first_purchase=True,
        section="buy",
        agent_tier="f",
    ) == (True, "ok")
    assert discount_matches_target(
        rule,
        panel_id=3,
        plan_id=10,
        category_id=None,
        customer_id=99,
        is_first_purchase=True,
        section="buy",
        agent_tier="f",
    ) == (False, "panel_mismatch")


def test_cat4_reserved_renewal_and_config_file_render() -> None:
    now = datetime(2026, 6, 1, 12, 0, tzinfo=UTC)
    assert evaluate_reservation_trigger(
        "date",
        now=now,
        used_bytes=0,
        data_limit=100,
        expire_at=now + timedelta(days=5),
        scheduled_date=now - timedelta(minutes=1),
    ) == (True, "date")
    assert evaluate_reservation_trigger(
        "multi",
        now=now,
        used_bytes=100,
        data_limit=100,
        expire_at=now + timedelta(days=10),
        conditions=["traffic", "expire"],
    ) == (True, "traffic")

    rendered = render_config_file(
        username="user_01",
        panel_name="de-main",
        payload_text="vless://example",
        rule=None,
        plan_title="Pro 50GB",
    )
    assert rendered.filename.endswith(".txt")
    assert b"vless://example" in rendered.content


def test_cat5_rich_tables_and_account_layout() -> None:
    html = render_table_html(
        [{"label": "Status", "value": "Active"}, {"label": "Traffic", "value": "10 / 50 GB"}], title="Service"
    )
    assert "Service" in html
    assert "Status" in html
    assert "<b>" in html

    plain = render_table_plain([{"label": "Status", "value": "Active"}], title="Service")
    assert "Service" in plain
    assert "Active" in plain

    defaults = default_account_layout()
    assert len(defaults) >= 1
    normalized = normalize_account_layout([["sub_link", "unknown_btn"], ["renew"]])
    assert len(normalized) >= 1


def test_cat6_7_8_antispam_proxy_card_and_masked_logs() -> None:
    tracker = AntiSpamTracker()
    for _ in range(3):
        v = tracker.check(
            shop_id=1,
            telegram_id=42,
            max_messages=3,
            window_seconds=10,
            mute_seconds=30,
            now=1000.0,
        )
        assert v.allowed is True
    blocked = tracker.check(
        shop_id=1,
        telegram_id=42,
        max_messages=3,
        window_seconds=10,
        mute_seconds=30,
        now=1001.0,
    )
    assert blocked.allowed is False
    assert blocked.just_muted is True
    assert blocked.muted_seconds_left > 0

    assert validate_proxy_url("socks5://user:pass@127.0.0.1:1080") == "socks5://user:pass@127.0.0.1:1080"
    try:
        validate_proxy_url("ftp://bad.example.com")
        raise AssertionError("ftp scheme should raise ValueError")
    except ValueError:
        pass
    assert (
        resolve_telegram_proxy(
            {"proxy_telegram_enabled": True, "proxy_telegram_url": "http://127.0.0.1:8080"}
        )
        == "http://127.0.0.1:8080"
    )
    assert (
        resolve_panel_proxy({"proxy_panel_enabled": False, "proxy_panel_url": "http://127.0.0.1:8080"})
        is None
    )

    assert normalize_card("6037-9911-2222-3333") == "6037991122223333"

    raw_log = "bot 123456789:AAH_SecretToken_12345678901234567890 Bearer eyJhbGciOi card=6037991122223333 password=mysecret"
    masked = mask_log_text(raw_log)
    assert "AAH_SecretToken" not in masked
    assert "6037991122223333" not in masked
    assert "mysecret" not in masked

    with tempfile.TemporaryDirectory() as tmp:
        d = pathlib.Path(tmp)
        (d / "app.log").write_text(
            "INFO ok\nERROR failed token=123456789:AAH_SecretToken_12345678901234567890\n"
        )
        files = list_log_files(d)
        assert len(files) == 1
        err_lines = read_masked_logs(d, "app.log", errors_only=True, tail_lines=50)
        assert len(err_lines) == 1
        assert "AAH_SecretToken" not in err_lines[0]
        try:
            read_masked_logs(d, "../etc/passwd")
            raise AssertionError("Path traversal should fail")
        except ValueError:
            pass
