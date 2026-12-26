from paurubot.core import emergency, settings
from paurubot.db.models import Order, OrderKind, OrderStatus, Service, ServiceStatus
from tests import factories


async def test_claim(session):
    shop = await factories.shop(session)
    c = await factories.customer(session, shop)
    panel = await factories.panel(session, shop)
    s = Service(
        shop_id=shop.id,
        customer_id=c.id,
        panel_id=panel.id,
        panel_username="rescue",
        status=ServiceStatus.EXPIRED,
    )
    session.add(s)
    await session.flush()
    args = (session, shop.id, c.id, s.id)
    assert not await emergency.claim(*args)
    await settings.set_many(session, shop.id, {"emergency_enabled": True})
    assert not await emergency.claim(*args)
    session.add(
        Order(
            shop_id=shop.id,
            customer_id=c.id,
            service_id=s.id,
            kind=OrderKind.PURCHASE,
            status=OrderStatus.COMPLETED,
            amount=100,
        )
    )
    await session.flush()
    assert not await emergency.claim(session, shop.id, (await factories.customer(session, shop)).id, s.id)
    await settings.set_many(session, shop.id, {"emergency_plans": [123]})
    assert not await emergency.claim(*args)
    await settings.set_many(session, shop.id, {"emergency_plans": []})
    from paurubot.ledger import wallet

    await settings.set_many(session, shop.id, {"emergency_price": 50})
    assert not await emergency.claim(*args, confirmed=50)
    await wallet.topup(session, shop.id, c.id, 100, provider="test", payment_id=900)
    assert not await emergency.claim(*args, confirmed=51)
    await settings.set_many(session, shop.id, {"emergency_review": True})
    await settings.set_many(session, shop.id, {"emergency_on_expiry": False})
    assert not await emergency.claim(*args, confirmed=50)
    assert s.emergency_review is None
    await settings.set_many(session, shop.id, {"emergency_on_expiry": True})
    receipt = []
    assert not await emergency.claim(*args, confirmed=50, receipt=receipt)
    assert not await emergency.cancel(session, await factories.customer(session, shop), s.id, receipt[0])
    assert await emergency.cancel(session, c, s.id, receipt[0])
    old = receipt.pop()
    assert not await emergency.claim(*args, confirmed=50, receipt=receipt)
    assert not await emergency.approve(session, shop.id, s.id, old)
    assert not await emergency.approve(session, shop.id + 1, s.id, receipt[0])
    assert not await emergency.approve(session, shop.id, s.id, "bad")
    assert await emergency.approve(session, shop.id, s.id, receipt[0])
    assert not await emergency.approve(session, shop.id, s.id, receipt[0])
    result = await emergency.claim(*args, confirmed=50)
    assert result and result.amount == 50
    assert await emergency.today(session, shop.id) == [("paid", 1, 50)]
    assert not await emergency.today(session, shop.id + 1)
    assert not await emergency.claim(*args, confirmed=50)
    assert result and result.params["origin_service"] == s.id
    assert not await emergency.claim(*args)


def test_emergency_gb():
    import pytest

    settings._check("emergency_gb", 1)
    settings._check("emergency_gb", 20)
    with pytest.raises(settings.SettingError):
        settings._check("emergency_gb", 21)


def test_emergency_hours():
    import pytest

    settings._check("emergency_hours", 1)
    settings._check("emergency_hours", 72)
    with pytest.raises(settings.SettingError):
        settings._check("emergency_hours", 73)


def test_emergency_cooldown():
    import pytest

    settings._check("emergency_cooldown", 1)
    settings._check("emergency_cooldown", 365)
    with pytest.raises(settings.SettingError):
        settings._check("emergency_cooldown", 366)


def test_emergency_minimum():
    import pytest

    settings._check("emergency_minimum", 0)
    settings._check("emergency_minimum", 1000000000)
    with pytest.raises(settings.SettingError):
        settings._check("emergency_minimum", 1000000001)


def test_emergency_daily():
    import pytest

    settings._check("emergency_daily", 0)
    settings._check("emergency_daily", 1000000)
    with pytest.raises(settings.SettingError):
        settings._check("emergency_daily", 1000001)


def test_emergency_price():
    import pytest

    settings._check("emergency_price", 0)
    settings._check("emergency_price", 1000000000)
    with pytest.raises(settings.SettingError):
        settings._check("emergency_price", 1000000001)


def test_window():
    import pytest

    for bad in (0, 169):
        with pytest.raises(settings.SettingError):
            settings._check("emergency_ttl", bad)


async def test_parked_scope(session):
    shop = await factories.shop(session)
    c = await factories.customer(session, shop)
    for source in ("bot", "emergency"):
        session.add(
            Order(
                shop_id=shop.id,
                customer_id=c.id,
                kind=OrderKind.PURCHASE,
                status=OrderStatus.PROVISIONING,
                source=source,
                params={"create": {"parked": True}},
            )
        )
    await session.flush()
    rows = await emergency.uncertain(session, shop.id)
    assert len(rows) == 1 and rows[0].source == "emergency"
    assert not await emergency.uncertain(session, shop.id + 1)
    assert not await emergency.uncertain(session, shop.id, rows[0].id)


async def _pack_service(session, kind, **options):
    shop = await factories.shop(session)
    c = await factories.customer(session, shop)
    panel = await factories.panel(session, shop, kind, **options)
    s = Service(
        shop_id=shop.id,
        customer_id=c.id,
        panel_id=panel.id,
        panel_username="rescue",
        status=ServiceStatus.LIMITED,
    )
    session.add(s)
    await session.flush()
    session.add(
        Order(
            shop_id=shop.id,
            customer_id=c.id,
            service_id=s.id,
            kind=OrderKind.PURCHASE,
            status=OrderStatus.COMPLETED,
            amount=100,
        )
    )
    await settings.set_many(session, shop.id, {"emergency_enabled": True})
    await session.flush()
    return s, c


async def test_emergency_additional_panels(session):
    from paurubot.db.models import PanelKind

    for kind, options in [
        (PanelKind.MARZNESHIN, {"service_ids": [4]}),
        (PanelKind.REMNAWAVE, {"squad_ids": ["id"]}),
        (PanelKind.MARZNESHIN, {}),
    ]:
        s, c = await _pack_service(session, kind, **options)
        assert bool(await emergency.claim(session, c.shop_id, c.id, s.id)) == bool(options)


async def test_auto_emergency_consent(session):
    from paurubot.db.models import PanelKind
    from paurubot.ledger import wallet
    from paurubot.ledger.accounts import wallet_balance

    s, c = await _pack_service(session, PanelKind.MARZBAN)
    await settings.set_many(session, c.shop_id, {"emergency_auto": True, "emergency_price": 50})
    await wallet.topup(session, c.shop_id, c.id, 100, provider="test", payment_id=901)
    assert not await emergency.claim(session, c.shop_id, c.id, s.id, automatic=True)
    s.status = ServiceStatus.ACTIVE
    await session.flush()
    assert not await emergency.consent(session, c, s.id, [51, 1, 24])
    assert await emergency.consent(session, c, s.id, [50, 1, 24])
    assert await emergency.consent(session, c, s.id, [])
    assert "emergency_consent" not in s.alerts_sent
    assert await emergency.consent(session, c, s.id, [50, 1, 24])
    s.status = ServiceStatus.LIMITED
    await session.flush()
    assert await emergency.claim(session, c.shop_id, c.id, s.id, automatic=True)
    assert await wallet_balance(session, c.shop_id, c.id) == 50
    assert "emergency_consent" not in s.alerts_sent


def test_emergency_parent_lock():
    from paurubot.core import child_features

    cfg = {"emergency_enabled": True, "emergency_auto": True}
    child_features.apply_to_settings(cfg, {"emergency_packs": False})
    assert not any(cfg.values())
    assert "emergency_enabled" in child_features.locked_setting_keys({"emergency_packs": False})
