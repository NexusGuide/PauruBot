import pytest

from paurubot.core import orders, settings, surprise
from paurubot.db.models import OrderKind
from tests import factories

P = surprise.PREFIX


@pytest.fixture
async def env(session):
    shop = await factories.shop(session)
    c = await factories.customer(session, shop)
    plan = await factories.plan(session, shop, await factories.panel(session, shop))
    draft = orders.Draft(OrderKind.PURCHASE, plan, None, {}, 100000)
    return shop, c, draft


async def test_stable(session, env):
    shop, c, d = env
    assert (await orders.create(session, c, d)).amount == 100000
    await settings.set_many(session, shop.id, {P + "low": 1000, P + "high": 5000})
    a = await orders.create(session, c, d)
    assert 1000 <= a.code_discount <= 5000
    assert a.amount + a.code_discount == 100000
    assert await orders.cancel(session, a.id)
    b = await orders.create(session, c, d)
    assert b.params["surprise"] == a.params["surprise"]
    assert (await orders.create(session, c, d, source="bulk")).code_discount == 0


async def test_best(session, env):
    shop, c, d = env
    await settings.set_many(
        session, shop.id, {P + "low": 1000, P + "high": 1000, P + "min_pct": 15, P + "max_pct": 15}
    )
    o = await orders.create(session, c, d)
    assert o.amount == 85000 and o.params["surprise"]["rule"] == "percent"


async def test_budget(session, env):
    shop, c, d = env
    await settings.set_many(
        session,
        shop.id,
        {
            P + "low": 2000,
            P + "high": 2000,
            P + "fixed_budget": 2000,
            P + "min_pct": 1,
            P + "max_pct": 1,
            P + "percent_budget": 1000,
        },
    )
    a = await orders.create(session, c, d)
    assert a.code_discount == 2000
    assert (await orders.create(session, c, d)).code_discount == 1000
    assert (await orders.create(session, c, d)).code_discount == 0
    assert await orders.cancel(session, a.id)
    assert (await orders.create(session, c, d)).code_discount == 2000


async def test_minimum(session, env):
    shop, c, d = env
    await settings.set_many(session, shop.id, {P + "minimum": 100001, P + "low": 1, P + "high": 1})
    assert not (await orders.create(session, c, d)).code_discount


async def test_plans(session, env):
    shop, c, d = env
    await settings.set_many(session, shop.id, {P + "plans": [d.plan.id + 1], P + "low": 1, P + "high": 1})
    assert not (await orders.create(session, c, d)).code_discount


async def test_quota(session, env):
    shop, c, d = env
    await settings.set_many(session, shop.id, {P + "quota": 1, P + "low": 222, P + "high": 222})
    a = await orders.create(session, c, d)
    assert a.code_discount == 222
    assert not (await orders.create(session, c, d)).code_discount
    assert (await orders.create(session, await factories.customer(session, shop), d)).code_discount == 222


async def test_renew(session, env):
    shop, c, d = env
    d.kind = OrderKind.RENEW
    await settings.set_many(session, shop.id, {P + "low": 200, P + "high": 200})
    assert not (await orders.create(session, c, d)).code_discount
    await settings.set_many(session, shop.id, {P + "renew": True})
    assert (await orders.create(session, c, d)).code_discount == 200


async def test_webapp(session, env):
    from paurubot.api.routes.webapp import order_view

    shop, c, d = env
    await settings.set_many(session, shop.id, {P + "low": 111, P + "high": 9000})
    a = await orders.create(session, c, d)
    b = await orders.create(session, c, d, source="webapp")
    assert a.amount == b.amount and order_view(b)["surprise"]
    assert "draw_seed" not in order_view(b)["params"]


async def test_ledger(session, env):
    shop, c, d = env
    await settings.set_many(session, shop.id, {P + "low": 111, P + "high": 111})
    a = await orders.create(session, c, d)
    assert [o.id for o in await surprise.ledger(session, shop.id)] == [a.id]
    assert not await surprise.ledger(session, shop.id + 1)
    assert not await surprise.ledger(session, shop.id, a.id)


async def test_usage(session, env):
    from paurubot.db.models import OrderStatus

    shop, c, d = env
    await settings.set_many(session, shop.id, {P + "low": 111, P + "high": 111})
    a = await orders.create(session, c, d)
    month = a.params["surprise"]["month"]
    assert await surprise.summary(session, shop.id, month) == [("fixed", True, 1, 111)]
    a.status = OrderStatus.COMPLETED
    await session.flush()
    assert await surprise.summary(session, shop.id, month) == [("fixed", False, 1, 111)]
    a.status = OrderStatus.REFUNDED
    await session.flush()
    assert not await surprise.summary(session, shop.id, month)
