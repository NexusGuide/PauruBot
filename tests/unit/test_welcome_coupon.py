from sqlalchemy import select

from paurubot.core.referral import complete_onboarding, join_by_code
from paurubot.core.settings import defaults
from paurubot.db.models import DiscountCode
from tests import factories


async def test_invited(session):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    a = await factories.customer(session, shop, telegram_id=421111)
    b = await factories.customer(session, shop)
    c = await factories.customer(session, shop)
    cfg = {**defaults(), "welcome_coupon_percent": 12}
    assert await join_by_code(session, b, "421111", cfg)
    await complete_onboarding(session, shop.id, c, cfg, ref_telegram_id=a.telegram_id)
    rows = await session.scalars(select(DiscountCode.customer_id).where(DiscountCode.shop_id == shop.id))
    assert sorted(rows.all()) == sorted([b.id, c.id])
