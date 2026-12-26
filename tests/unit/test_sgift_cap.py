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
