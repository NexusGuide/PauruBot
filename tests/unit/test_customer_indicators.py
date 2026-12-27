from datetime import timedelta

from paurubot.core.customer_indicators import indicators
from paurubot.db.base import utcnow
from paurubot.db.models import Payment, PaymentPurpose, PaymentStatus
from tests import factories


async def test_indicators(session):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    c = await factories.customer(session, shop)
    other = await factories.customer(session, shop)
    c.created_at = utcnow() - timedelta(days=3)
    for i, (owner, reason) in enumerate([(c, "rejected"), (c, "expired"), (other, "rejected")]):
        session.add(
            Payment(
                customer_id=owner.id,
                shop_id=shop.id,
                idempotency_key=f"test{i}",
                purpose=PaymentPurpose.TOPUP,
                provider="card",
                amount=500,
                status=PaymentStatus.FAILED,
                receipt_text="example",
                failure_reason=reason,
            )
        )
    await session.flush()
    assert await indicators(session, c) == {"days": 3, "rejected": 1}
