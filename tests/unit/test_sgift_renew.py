from paurubot.core.sale_gifts import available, issue
from paurubot.db.models import OrderKind
from tests.unit.test_sale_gifts import paid


async def test_renew(session):  # type: ignore[no-untyped-def]
    c, o = await paid(session, OrderKind.RENEW)
    cfg = {"sale_gift_gb": 1, "sale_gift_renew": True}
    await issue(session, o, c, cfg)

    assert available(o)
