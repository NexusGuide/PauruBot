"""Unit tests for trial & renewal bug fixes and multi-panel / sub-GB / hourly trials."""

from __future__ import annotations

from datetime import UTC, datetime, timedelta

import pytest
from sqlalchemy import select, update

from paurubot.core import auto_renew, catalog, orders, resale, trials
from paurubot.core import settings as shop_settings
from paurubot.db.models import (
    Job,
    JobStatus,
    Location,
    Order,
    OrderKind,
    Panel,
    Plan,
    Service,
    ServiceStatus,
)
from paurubot.panels import GB
from paurubot.provisioning import lifecycle
from paurubot.provisioning import renewal_policy as rp
from tests import factories
from tests.unit.test_reseller_bot import TOKEN
from tests.unit.test_reseller_bot import env as env  # noqa: F401  (fixture)


def test_configured_trial_panel_ids_precedence() -> None:
    assert trials._configured_panel_ids({"trial_panel_ids": [5, 2], "trial_panel_id": 9}) == [5, 2]
    assert trials._configured_panel_ids({"trial_panel_ids": [], "trial_panel_id": 9}) == [9]
    assert trials._configured_panel_ids({"trial_panel_ids": [], "trial_panel_id": None}) == []


def test_renewal_policy_carry_queued_preserves_extend_carry() -> None:
    assert (
        rp.policy_for(OrderKind.RENEW, "extend_carry", queued=True, carry_queued=True)
        == rp.MODE_POLICIES["extend_carry"]
    )
    assert (
        rp.policy_for(OrderKind.RENEW, "extend_carry", queued=True, carry_queued=False)
        == rp.MODE_POLICIES["extend_reset"]
    )


def test_target_for_reads_queued_start_at_and_carries_only_before_expiry() -> None:
    now = datetime.now(UTC)
    service = Service(
        status=ServiceStatus.ACTIVE,
        expire_at=now + timedelta(days=10),
        data_limit=20 * GB,
        used_bytes=8 * GB,
    )
    plan = Plan(days=30, data_gb=50)
    order = Order(kind=OrderKind.RENEW, params={"queued_start_at": (now + timedelta(days=2)).isoformat()})
    early = lifecycle._target_for(service, order, plan, "extend_carry", queued=True)
    assert early["policy"]["volume"] == "append" and early["reset"] is False

    order.params = {"queued_start_at": (now + timedelta(days=20)).isoformat()}
    late = lifecycle._target_for(service, order, plan, "extend_carry", queued=True)
    assert late["policy"]["volume"] == "reset" and late["reset"] is True


async def test_reset_non_buyers_covers_reseller_bot_trial_grants(session) -> None:  # type: ignore[no-untyped-def]
    from paurubot.core.shops import create_shop
    from paurubot.db.models import ResellerProfile, TrialGrant

    owner = await factories.shop(session, "Owner")
    reseller = await factories.customer(session, owner)
    profile = ResellerProfile(shop_id=owner.id, customer_id=reseller.id)
    session.add(profile)
    await session.flush()
    child = await create_shop(session, "Child", parent_id=owner.id)
    child.reseller_profile_id = profile.id
    buyer = await factories.customer(session, owner)
    trial_customer = await factories.customer(session, child)
    session.add_all(
        [
            TrialGrant(shop_id=owner.id, customer_id=buyer.id, generation=1, status="issued"),
            TrialGrant(shop_id=child.id, customer_id=trial_customer.id, generation=1, status="issued"),
        ]
    )
    await session.flush()

    preview = await trials.reset_preview(session, owner.id)
    assert preview["all"] == 2 and preview["non_buyers"] == 2
    reset, generation = await trials.reset_non_buyers(session, owner.id)
    assert (reset, generation) == (2, 1)
    grants = list(
        await session.scalars(
            select(TrialGrant).where(TrialGrant.customer_id.in_([buyer.id, trial_customer.id]))
        )
    )
    assert len(grants) == 2 and all(grant.generation < 0 for grant in grants)


def test_settle_service_preserves_on_hold_when_expire_unchanged() -> None:
    service = Service(
        status=ServiceStatus.ON_HOLD,
        data_limit=10 * GB,
        used_bytes=0,
        expire_at=None,
    )
    order = Order(kind=OrderKind.EXTRA_VOLUME)
    target = {
        "set_expire": False,
        "expire": None,
        "limit": 20 * GB,
        "reset": False,
        "before": {"status": ServiceStatus.ON_HOLD.value},
    }
    lifecycle._settle_service(service, order, None, target, verified=False)
    assert service.status == ServiceStatus.ON_HOLD
    assert service.data_limit == 20 * GB


async def test_trial_skips_unhealthy_national_and_full_capacity_panels(session) -> None:  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    unhealthy = await factories.panel(session, shop)
    unhealthy.is_healthy = False
    national = await factories.panel(session, shop)
    national.national_mode = True
    full = await factories.panel(session, shop)
    full.capacity = 1
    good = await factories.panel(session, shop)
    customer = await factories.customer(session, shop)
    existing = Service(
        shop_id=shop.id,
        customer_id=customer.id,
        panel_id=full.id,
        panel_username="taken",
        status=ServiceStatus.ACTIVE,
        sub_token="tok-full-cap-1",
    )
    session.add(existing)
    await session.flush()

    avail = await trials.options(session, customer)
    assert [p.id for p in avail] == [good.id]
    order = await trials.request(session, customer)
    assert order.params["panel_id"] == good.id


async def test_multi_panel_trial_choice_and_sub_gb_hourly_params(session) -> None:  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    p1 = await factories.panel(session, shop)
    p2 = await factories.panel(session, shop)
    p3 = await factories.panel(session, shop)
    await shop_settings.set_many(
        session,
        shop.id,
        {
            "trial_panel_ids": [p3.id, p1.id],
            "trial_choose_panel": True,
            "trial_hours": 6,
            "trial_mb": 300,
        },
    )
    await session.execute(update(Job).where(Job.status == JobStatus.QUEUED).values(status=JobStatus.CANCELED))
    await session.commit()

    customer = await factories.customer(session, shop)
    opts = await trials.options(session, customer)
    assert [p.id for p in opts] == [p3.id, p1.id]

    with pytest.raises(trials.TrialError, match="trial_panel_unavailable"):
        await trials.request(session, customer, panel_id=p2.id)

    order = await trials.request(session, customer, panel_id=p1.id)
    assert order.params["panel_id"] == p1.id
    assert order.params["hours"] == 6
    assert order.params["mb"] == 300


async def test_trial_allow_again_uses_parent_generation_on_reseller_bot(session, env) -> None:  # type: ignore[no-untyped-def]
    shop = env["shop"]
    await shop_settings.set_many(session, shop.id, {"resale_trial_fee": 0, "trial_generation": 4})
    child = await resale.connect(session, env["profile"], TOKEN, "Reseller Trial Bot")
    await resale.allow_feature(session, env["profile"], "trial", True)
    await session.commit()
    await resale.update(session, child, {"trial_enabled": True})
    await session.commit()
    shop_settings.invalidate(child.id)
    shop_settings.invalidate(shop.id)

    customer = await factories.customer(session, child, telegram_id=77001)
    await trials.request(session, customer)
    await session.commit()

    assert await trials.allow_again(session, customer) is True
    await session.commit()
    order2 = await trials.request(session, customer)
    assert order2.kind == OrderKind.TRIAL


async def test_location_plans_visible_for_service_and_cross_location_blocked(session) -> None:  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    loc_de = Location(shop_id=shop.id, title="Germany", flag="DE", is_active=True)
    loc_tr = Location(shop_id=shop.id, title="Turkey", flag="TR", is_active=True)
    session.add_all([loc_de, loc_tr])
    await session.flush()

    panel_de = await factories.panel(session, shop)
    panel_de.location_id = loc_de.id
    panel_tr = await factories.panel(session, shop)
    panel_tr.location_id = loc_tr.id
    await session.flush()

    plan_de = Plan(
        shop_id=shop.id,
        title="DE 30G",
        panel_id=None,
        location_id=loc_de.id,
        days=30,
        data_gb=30,
        price=200_000,
        renewable=True,
        is_active=True,
    )
    plan_tr = Plan(
        shop_id=shop.id,
        title="TR 30G",
        panel_id=None,
        location_id=loc_tr.id,
        days=30,
        data_gb=30,
        price=90_000,
        renewable=True,
        is_active=True,
    )
    session.add_all([plan_de, plan_tr])
    customer = await factories.customer(session, shop)
    service = Service(
        shop_id=shop.id,
        customer_id=customer.id,
        panel_id=panel_de.id,
        plan_id=plan_de.id,
        panel_username="de_user",
        status=ServiceStatus.ACTIVE,
        expire_at=datetime.now(UTC) + timedelta(days=5),
        data_limit=30 * GB,
        sub_token="tok-loc-renew-1",
    )
    session.add(service)
    await session.flush()

    offered = await catalog.plans_for_service(session, shop.id, customer, service)
    assert [p.id for p in offered] == [plan_de.id]

    ok = await orders.draft(session, customer, OrderKind.RENEW, plan=plan_de, service=service)
    assert ok.plan == plan_de

    with pytest.raises(orders.OrderError, match="plan_wrong_panel"):
        await orders.draft(session, customer, OrderKind.RENEW, plan=plan_tr, service=service)


async def test_auto_renew_defers_instead_of_stopping_during_national_mode(session) -> None:  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    panel = await factories.panel(session, shop)
    plan = await factories.plan(session, shop, panel, price=100_000)
    customer = await factories.customer(session, shop)
    service = Service(
        shop_id=shop.id,
        customer_id=customer.id,
        panel_id=panel.id,
        plan_id=plan.id,
        panel_username="auto_nat",
        status=ServiceStatus.ACTIVE,
        expire_at=datetime.now(UTC) + timedelta(minutes=30),
        data_limit=10 * GB,
        used_bytes=9 * GB,
        auto_renew={"mode": "renew", "plan_id": plan.id},
        sub_token="tok-auto-nat-1",
    )
    session.add(service)
    panel.national_mode = True
    await session.flush()

    outcome = await auto_renew.run_service(session, service.id)
    assert outcome == "national_mode"
    assert not (service.auto_renew or {}).get("stopped")


async def test_one_trial_per_panel_until_every_panel_is_used(session) -> None:  # type: ignore[no-untyped-def]
    shop = await factories.shop(session, "Panel trials")
    first = await factories.panel(session, shop)
    second = await factories.panel(session, shop)
    await shop_settings.set_many(
        session,
        shop.id,
        {
            "trial_panel_ids": [first.id, second.id],
            "trial_choose_panel": True,
            "trial_once_per_panel": True,
        },
    )
    customer = await factories.customer(session, shop)
    await session.commit()

    assert [panel.id for panel in await trials.options(session, customer)] == [first.id, second.id]
    order = await trials.request(session, customer, panel_id=first.id)
    assert order.params["panel_id"] == first.id
    assert await trials.eligibility(session, customer) is None
    assert [panel.id for panel in await trials.options(session, customer)] == [second.id]

    with pytest.raises(trials.TrialError, match="trial_already_used"):
        await trials.request(session, customer, panel_id=first.id)
    second_order = await trials.request(session, customer, panel_id=second.id)
    assert second_order.params["panel_id"] == second.id
    assert await trials.eligibility(session, customer) == "trial_already_used"
    assert await trials.options(session, customer) == []


async def test_a_shop_can_still_allow_only_one_trial_in_total(session) -> None:  # type: ignore[no-untyped-def]
    shop = await factories.shop(session, "One trial shop")
    first = await factories.panel(session, shop)
    second = await factories.panel(session, shop)
    await shop_settings.set_many(
        session,
        shop.id,
        {
            "trial_panel_ids": [first.id, second.id],
            "trial_once_per_panel": False,
        },
    )
    customer = await factories.customer(session, shop)
    await session.commit()

    await trials.request(session, customer, panel_id=first.id)
    assert await trials.eligibility(session, customer) == "trial_already_used"
    assert await trials.options(session, customer) == []


def test_panel_trial_limits_override_the_shop_as_a_set() -> None:
    rules = {"trial_days": 3, "trial_hours": 0, "trial_gb": 2, "trial_mb": 0}
    assert trials.panel_trial_limits(rules, Panel(options={})) == {
        "days": 3,
        "hours": 0,
        "gb": 2,
        "mb": 0,
    }
    assert trials.panel_trial_limits(rules, Panel(options={"trial_hours": 24, "trial_mb": 500})) == {
        "days": 0,
        "hours": 24,
        "gb": 0,
        "mb": 500,
    }
    assert trials.panel_trial_limits(rules, Panel(options={"trial_days": 7, "trial_gb": 5})) == {
        "days": 7,
        "hours": 0,
        "gb": 5,
        "mb": 0,
    }
    assert trials.panel_trial_limits(rules, Panel(options={"trial_hours": 12, "trial_gb": 3})) == {
        "days": 0,
        "hours": 12,
        "gb": 3,
        "mb": 0,
    }


async def test_a_trial_order_uses_the_panel_trial_limits(session) -> None:  # type: ignore[no-untyped-def]
    shop = await factories.shop(session, "Panel trial limits")
    panel = await factories.panel(session, shop)
    panel.options = {**(panel.options or {}), "trial_days": 4, "trial_mb": 700}
    await shop_settings.set_many(
        session,
        shop.id,
        {"trial_panel_ids": [panel.id], "trial_days": 1, "trial_gb": 1},
    )
    customer = await factories.customer(session, shop)
    await session.commit()

    order = await trials.request(session, customer)
    assert order.params["panel_id"] == panel.id
    assert order.params["days"] == 4
    assert order.params["mb"] == 700
    assert "hours" not in order.params


async def test_owner_trials_toggle(session, monkeypatch):
    from paurubot.config import get_settings

    shop = await factories.shop(session)
    panel = await factories.panel(session, shop, trial_daily_quota=1)
    c = await factories.customer(session, shop)
    other = await factories.customer(session, shop)
    monkeypatch.setattr(get_settings(), "owner_telegram_ids", [c.telegram_id])
    await shop_settings.set_many(session, shop.id, {"trial_panel_ids": [panel.id], "trial_daily_quota": 1})
    await trials.request(session, c, panel_id=panel.id)
    assert await trials.eligibility(session, c) is not None
    await shop_settings.set_many(session, shop.id, {"trial_owner_unlimited": True})
    assert not await trials.has_used_current(session, c)
    assert await trials.eligibility(session, other) == "trial_quota_reached"
    await trials.request(session, c, panel_id=panel.id)
    await shop_settings.set_many(session, shop.id, {"trial_owner_unlimited": False})
    assert await trials.eligibility(session, c) is not None
