from datetime import timedelta
from uuid import uuid4

from paurubot.api.routes.admin.commerce import receipt_matches
from paurubot.db.base import utcnow
from paurubot.db.models import Payment, PaymentPurpose, PaymentStatus
from tests import factories


async def test_same_shop_amount_and_time(session):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    other = await factories.shop(session)
    cust = await factories.customer(session, shop)
    outsider = await factories.customer(session, other)
    now = utcnow()

    def add(**changes):  # type: ignore[no-untyped-def]
        fields = {
            "shop_id": shop.id,
            "customer_id": cust.id,
            "amount": 50000,
            "status": PaymentStatus.PENDING,
            "provider": "card",
            "purpose": PaymentPurpose.TOPUP,
            "idempotency_key": str(uuid4()),
        }
        row = Payment(**(fields | changes))
        session.add(row)
        return row

    source = add(status=PaymentStatus.VERIFYING)
    match = add(created_at=now - timedelta(minutes=119))
    add(created_at=now - timedelta(minutes=121))
    add(shop_id=other.id, customer_id=outsider.id)
    add(currency="USD")
    add(amount=100)
    add(status=PaymentStatus.PAID)
    add(expires_at=now - timedelta(seconds=5))
    await session.flush()
    rows = await receipt_matches(session, source, 120)
    assert [r["id"] for r in rows] == [match.id]
    assert await receipt_matches(session, source, 60) == []
