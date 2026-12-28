"""Offline parity at the public Python boundary, including the opt-in PyO3 dispatch."""

from contextlib import ExitStack
from datetime import UTC, datetime, timedelta
from itertools import product
from types import SimpleNamespace as Row
from unittest.mock import patch

from aiogram.enums import ChatMemberStatus

from paurubot import _pauru
from paurubot.core import (
    account_auto_renew,
    apps,
    auto_renew,
    broadcasts,
    bulk,
    cards,
    channels,
    customer_preferences,
    growth,
    orders,
    panel_accounts,
    phones,
    referral_rewards,
    reseller_ranking,
    resellers,
    tickets,
)

modules = (
    auto_renew,
    account_auto_renew,
    bulk,
    orders,
    panel_accounts,
    resellers,
    referral_rewards,
    growth,
    tickets,
    broadcasts,
    phones,
    cards,
    customer_preferences,
    reseller_ranking,
    channels,
    apps,
)
now = datetime(2026, 1, 1, tzinfo=UTC)


class Traced:
    def __init__(self):
        self.called = set()

    def __getattr__(self, key):
        def call(*args):
            result = getattr(_pauru, key)(*args)
            self.called.add(key)
            return result

        return call


def cases():
    seller = Row(is_current=True, is_metered=True, discount_percent=30)
    buyer = Row(display_name="علی", reseller_profile=seller, is_reseller=True)
    plan = Row(
        id=7,
        price=100,
        renewable=True,
        renew_custom_enabled=True,
        day_price=1,
        data_gb=1,
        gb_price=2,
        audience="resellers",
        renew_packages_enabled=True,
        renew_packages=[dict(days=1, gb=10, price=1)],
    )
    for status, used, mode, days in product(
        ("active", "expired", "limited", "disabled"),
        (0, 2**30 - 2**28, 2**30),
        ("renew", "extra", "bad"),
        (-1, 30),
    ):
        row = Row(
            plan=plan,
            plan_id=6,
            status=status,
            is_trial=False,
            used_bytes=used,
            data_limit=2**30,
            expire_at=now + timedelta(days=days),
            auto_renew=dict(mode=mode, gb=5, days=3, plan_id=7),
            panel=Row(options={}, base_url="https://example.org///"),
        )
        yield auto_renew.is_on(row)
        yield auto_renew.wanted(row, now)
        yield account_auto_renew.is_on(row)
        yield account_auto_renew.wants_renewal(row, now)
        yield account_auto_renew.choices(row)
        yield orders.combined_due(row, now + timedelta(days=2))
        yield orders.upgradable(plan, row, 99)
        yield panel_accounts.can_buy_days(row, plan)
        yield panel_accounts.login_url(row)
    yield panel_accounts.offered_to(plan, buyer)
    yield panel_accounts.custom_renewal(plan)
    yield resellers.metered(buyer)
    for n in (-1, 0, 1, 5, 30, 31, 1000, 1001, 2**63 - 1, 2**70):
        cfg = dict(
            bulk_buy_enabled=True,
            bulk_buy_max=n,
            bulk_buy_tiers=[dict(min=2, percent=10), dict(min=5, percent=8)],
            referral_enabled=True,
            referral_config_every=n,
            referral_reward_mode="both",
            extra_gb_min=n,
            extra_gb_max=15,
        )
        yield bulk.allowed(cfg, buyer)
        yield bulk.tier_percent(cfg, n)
        yield orders.extra_bounds(cfg, "gb")
        yield orders.extra_choices(cfg, "gb")
        try:
            resellers.check_child_discount(seller, n)
        except resellers.ResellerError as exc:
            yield str(exc)
        else:
            yield True
        yield resellers.usage_amount(n, n)
        yield resellers.runway_from(1000, 99, n)
        yield reseller_ranking.score(n, n, 1)
        yield referral_rewards.config_on(cfg)
        yield referral_rewards.cash_on(cfg)
        yield referral_rewards.every(cfg)
        tiers = [dict(min_spent=v, id=i) for i, v in enumerate((30, 1, 30, 5))]
        yield growth.tier_for(tiers, n)
        yield growth.next_tier(tiers, n)
        yield growth.masked_id(n)
    for style, n in product(
        ("dice", "darts", "basketball", "football", "slot", "bowling", "rps", "bad"), range(66)
    ):
        yield growth.dice_wins(style, n)
    for a, b in product(range(-1, 4), repeat=2):
        try:
            yield growth.hand_result(a, b)
        except growth.GrowthError as exc:
            yield str(exc)
    for seconds in (0, 300, 301, 60 * 86400, 365 * 86400, 365 * 86400 + 1):
        when = now + timedelta(seconds=seconds)
        yield broadcasts.schedule_ok(when, now)
        try:
            yield orders.normalize_renew_start_at(when, now=now)
        except orders.OrderError as exc:
            yield str(exc)
    for status in ("open", "closed", "paused", "done", "canceled", "running", "failed"):
        ticket = Row(status=status, last_customer_at=now, last_staff_at=None, closed_at=now, id=33)
        yield tickets.awaiting_staff(ticket)
        yield tickets.can_reopen(ticket, {"ticket_reopen_days": 1})
        yield tickets.render_canned("{name} {ticket}" + "ی" * 4000, customer=buyer, ticket=ticket)
        job = Row(status=status, total=20, sent=4, failed=2, blocked=1, deleted=1, skipped=3, run=1)
        yield broadcasts.progress(job)
        yield broadcasts.should_stop(job, 1)
        yield broadcasts.should_stop(job, 2)
    for level in ("low", "normal", "high", "urgent", "other"):
        yield tickets.next_priority(level)
    for msg in ("Bot BLOCKED", "deleted"):
        yield broadcasts.undeliverable_reason(msg)
    for text in (
        "",
        "۱۲۳۴۵۶۷۸",
        "  پریا ",
        "٠٠٩٨٩١٢١٢٣٤٥٦٧",
        "09121234567",
        "4242424242424242",
        "１２３４５６７",
        "🙂👋🙌",
    ):
        yield growth.masked(text)
        yield phones.normalize(text)
        yield phones.allowed(text, ["+98"])
        yield cards.digits(text)
        yield cards.masked(text)
        yield customer_preferences.masked_phone(text)
        if text.isdigit():
            yield cards.luhn_ok(text)
    for status in (*ChatMemberStatus, "creator", "administrator", "member", "restricted", "left"):
        member = Row(status=status, is_member=False)
        yield channels.is_member(member)
        yield channels.is_admin(member)
    for key in ("vpn", "vpn_ios", "vpn_a_b", "VPN", "vpn_"):
        yield apps.select_download(
            [dict(group="vpn", target="ios"), dict(group="vpn", target="android")], key
        )


def run(implementation):
    with ExitStack() as stack:
        for module in modules:
            stack.enter_context(patch.object(module, "native", implementation))
        for module in (orders, tickets):
            stack.enter_context(patch.object(module, "utcnow", return_value=now))
        return list(cases())


if __name__ == "__main__":
    trace = Traced()
    baseline = run(None)
    actual = run(trace)
    for i, (a, b) in enumerate(zip(baseline, actual, strict=True)):
        assert type(a) is type(b) and a == b, (i, a, b)
    expected = {name for name in dir(_pauru) if name.startswith("op_")}
    assert len(expected) >= 50 and expected == trace.called, expected ^ trace.called
    print(f"{len(actual)} parity comparisons passed across {len(trace.called)} native operations")
