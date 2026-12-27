from paurubot.core.sale_gifts import issue
from tests.unit.test_sale_gifts import paid


async def test_valid(session):  # type: ignore[no-untyped-def]
    c, o = await paid(session)
    cfg = {"sale_gift_gb": 1, "sale_gift_valid": 1}
    await issue(session, o, c, cfg)

    assert o.params["sale_gift"]["until"] > 0
