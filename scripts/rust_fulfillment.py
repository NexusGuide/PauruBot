"""Compare the opt-in Rust extension with Python on detached orders and checkout data."""

from contextlib import ExitStack
from copy import deepcopy
from datetime import UTC, datetime, timedelta
from itertools import product
from types import SimpleNamespace as Row
from unittest.mock import patch

from paurubot import _pauru
from paurubot.core import (
    brand,
    cancellation,
    formatting,
    orders,
    own_panel,
    partner_bots,
    resale,
    sale_gifts,
    stock,
    trials,
    wheel_delivery,
)
from paurubot.db import base
from paurubot.db.models import OrderKind, PaymentStatus
from paurubot.payments import engine
from paurubot.provisioning import create_state as create
from paurubot.provisioning import (
    ipwatch,
    subscription,
)
from paurubot.provisioning import renewal_policy as policy
from paurubot.provisioning import renewal_state as renew

modules = (
    brand,
    cancellation,
    formatting,
    orders,
    own_panel,
    partner_bots,
    resale,
    sale_gifts,
    stock,
    trials,
    wheel_delivery,
    engine,
    create,
    renew,
    policy,
    subscription,
    ipwatch,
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


def lifecycle():
    for kind in (OrderKind.PURCHASE, OrderKind.MOVE, OrderKind.TRIAL, OrderKind.RENEW):
        order = Row(params={"other": 42}, kind=kind)
        for _ in range(5):
            for fn, args in (
                (create.attempt, (1, "name")),
                (create.park, ("قطع" * 120,)),
                (create.note_check, ("timeout",)),
                (create.unpark, ()),
                (create.note_resume, ()),
                (create.confirm, ()),
                (create.absent, ()),
            ):
                result = fn(order, *args)
                yield result, deepcopy(order.params), create.refundable(order)
    for state, new in product((None, *renew.STATES), (*renew.STATES, "invalid")):
        order = Row(
            kind=OrderKind.RENEW,
            params={"renewal": {"state": state, "history": [{"i": n} for n in range(20)]}},
        )
        before = deepcopy(order.params)
        try:
            renew.move(order, new, "الف" * 100)
        except renew.IllegalTransition:
            assert before == order.params
            yield "refused", state, new
        else:
            yield deepcopy(order.params), renew.is_settled(order)
        renew.park(order, "offline")
        yield renew.note_check(order, "نامعلوم" * 100), order.params
    for state, reset, done, attempted, protocol in product(
        (None, *renew.STATES), [False, True], [False, True], [False, True], [0, 1]
    ):
        params = dict(
            renewal=dict(state=state),
            target=dict(reset=reset),
            reset_done=done,
            reset_attempted=attempted,
            reset_protocol=protocol,
        )
        yield (
            renew.refundable(Row(kind=OrderKind.UPGRADE, params=params)),
            policy.reset_pending(params),
            policy.reset_untracked(params["target"], params),
        )
    for option, verify in product((True, False, None), repeat=2):
        yield policy.should_verify(dict(verify_renewals=option), Row(verify_changes=verify))
    for age, app in product((-1, 0, 1, 599, 600, 601), ("x", "y", None)):
        service = Row(sub_client="x", sub_fetched_at=now)
        yield subscription.client_seen(service, app, now + timedelta(seconds=age)), vars(service)
    for ip in ("127.0.0.1", "::1", "2001:db8::1", "bad", "0.1.2.3", "::ffff:10.0.0.1"):
        yield ipwatch.mask(ip)
    for limit in (-1, 0, 1, 3, 5):
        yield ipwatch.replaced(["a", "a", "b"], ["b", "d", "c"], limit)
        yield ipwatch.replaced(["a"], ["a", "b"], limit)


def checkout():
    cfg = dict(
        extras_enabled=True,
        extra_gb_price=10,
        extra_day_price=20,
        custom_buy_enabled=True,
        custom_panel_id=1,
        custom_min_gb=1,
        custom_max_gb=50,
        custom_min_days=1,
        custom_max_days=90,
        custom_base_price=50,
        custom_day_price=100,
        custom_gb_price=200,
    )
    for gb, days in product(range(1, 51), range(1, 7)):
        yield orders.custom_price(cfg, gb, days)
    for kind, disabled in product(("pasarguard", "marzban", "unknown"), (True, False)):
        panel = Row(kind=kind, options=dict(sell_extra_days=not disabled), national_mode=False)
        yield orders.service_extras(cfg, Row(is_trial=False, panel=panel, plan=None))
        panel.national_mode = True
        yield orders.can_change(Row(panel=panel), "renew")
        yield orders.can_change(Row(panel=panel), "gift")
    for value in (0, -1, True, 10, None, "5", 2**70):
        panel = Row(options=dict(trial_hours=value, trial_mb=value, trial_daily_quota=value))
        yield trials.panel_trial_limits({"trial_days": 3, "trial_gb": 4}, panel)
        yield trials.panel_quota(panel)
    for status, used, count in product(("active", "expired", "inactive", "deleted"), (0, 100), (0, 5)):
        account = Row(
            status=status,
            panel=Row(kind="pasarguard"),
            expire_at=None,
            data_limit=100,
            used_bytes=used,
            max_users=5,
            users_count=count,
        )
        yield own_panel.usable(account), own_panel.blocking_reason(account)
        yield cancellation.unused_share(account, 0)
    for mode in ("partner_panels", None):
        yield own_panel.is_own(Row(own_mode=mode, own_account_id=None))
    for val in (
        "--1",
        "²",
        "-۱٬۲۳۴",
        "",
        "green",
        "#AbC123",
        "#ghijkl",
        "rose",
        "bad",
        "  سلام    دنیا  " * 60,
        "الف\n\nب\r\nپ",
        "۱٬۲۳۴",
        "-12",
        "٣٢",
        "１２３",
        "1" * 16,
    ):
        yield brand.clean_notice(val), brand.clean_accent(val), brand.valid_accent(val)
        yield stock.split(val), formatting.parse_int(val)
    for fixed, cost, markup in product((0, 10, 500), range(1, 200, 7), (0, 5, 50, 100)):
        yield resale.retail(Row(prices={"1": fixed}, markup=markup), 1, cost)
    profile = Row(permissions=["other", "other"], parent_id=None)
    for on, feature in product((True, False), resale.FEATURES):
        resale.set_feature_right(profile, feature, on)
        resale.set_bot_right(profile, on)
        yield list(profile.permissions), resale.allowed_features(profile), resale.may_have_bot(profile, {})
    yield partner_bots.sanitize_allowed_gateways(["Card", " IRR ", "irr", "x", ""])
    for allowed in (None, [], [" "], [" x "], ["z"]):
        yield partner_bots.filter_allowed_groups([{"id": "x"}, {"id": "y"}], allowed)
    for queued, volume, fixed in product((False, True), repeat=3):
        yield formatting.processing_key(
            dict(queued=queued, queued_until=now.isoformat(), volume_only=volume, fixed_start=fixed)
        )
    for offset in (-1, 0, 1, 86400, 86401):
        yield formatting.days_left(now + timedelta(seconds=offset), now)
        yield wheel_delivery.expired(Row(delivery=dict(deadline=int(now.timestamp()) + offset)))
        yield sale_gifts.available(
            Row(status="completed", params=dict(sale_gift=dict(until=int(now.timestamp()) + offset)))
        )
    for provider, currency, status, n in product(
        ("card", "bbc", "cardpay", "other"),
        ("IRT", "IRR", "USD"),
        (PaymentStatus.DISPUTED, "pending"),
        (-1, 0, 123, 2**70),
    ):
        payment = Row(
            provider=provider,
            provider_currency=currency,
            provider_amount=n,
            amount=10,
            status=status,
            meta=dict(disputed_tx=True, disputed_amount=n),
        )
        yield (
            engine.disputed_credit(payment),
            engine.manually_reviewable(payment),
            engine.exact_rial(payment),
            engine.amount_to_pay(payment),
        )


def run(implementation):
    with ExitStack() as stack:
        for module in modules:
            stack.enter_context(patch.object(module, "native", implementation))
        for module in (base, create, renew, wheel_delivery, sale_gifts):
            stack.enter_context(patch.object(module, "utcnow", return_value=now))
        return list(lifecycle()) + list(checkout())


if __name__ == "__main__":
    for invalid in ("--1", "²"):
        assert formatting.parse_int(invalid) is None
    trace = Traced()
    baseline = run(None)
    actual = run(trace)
    for i, (a, b) in enumerate(zip(baseline, actual, strict=True)):
        assert type(a) is type(b) and a == b, (i, a, b)
    expected = {name for name in dir(_pauru) if name.startswith("flow_")}
    assert len(expected) >= 50 and expected <= trace.called, expected - trace.called
    print(f"{len(actual)} parity comparisons passed across {len(expected)} native fulfillment operations")
