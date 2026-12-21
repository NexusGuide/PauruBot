import pytest

from paurubot.audit.log import Actor
from paurubot.core.customer_risk import risk
from tests import factories


async def test_per_shop(session):  # type: ignore[no-untyped-def]
    a = await factories.customer(session, await factories.shop(session))
    b = await factories.customer(session, await factories.shop(session), telegram_id=a.telegram_id)
    who = Actor.system()
    assert await risk(session, a.shop_id, a.telegram_id, who, "high") == "high"
    assert await risk(session, b.shop_id, b.telegram_id, who) == "none"
    with pytest.raises(ValueError):
        await risk(session, a.shop_id, a.telegram_id, who, "bad")
