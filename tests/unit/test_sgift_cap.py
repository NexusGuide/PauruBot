from paurubot.core.sale_gifts import available, issue
from tests.unit.test_sale_gifts import paid


async def test_cap(session):  # type: ignore[no-untyped-def]
    c, o = await paid(session)
    cfg = {"sale_gift_gb": 2, "sale_gift_cap": 1}
    await issue(session, o, c, cfg)
    assert available(o)
    _, o = await paid(session, c=c)
    await issue(session, o, c, cfg)
    assert not available(o)


async def test_shop_count(session) -> None:  # type: ignore[no-untyped-def]
    from paurubot.db.models import Shop
    from tests import factories

    c, o = await paid(session)
    cfg = {"sale_gift_gb": 1, "sale_gift_shop_cap": 1}
    await issue(session, o, c, cfg)
    assert available(o)
    other = await factories.customer(session, await session.get(Shop, c.shop_id))
    _, order = await paid(session, c=other)
    await issue(session, order, other, cfg)
    assert not available(order)
    c2, o2 = await paid(session)
    await issue(session, o2, c2, cfg)
    assert available(o2)
