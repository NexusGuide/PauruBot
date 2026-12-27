from datetime import timedelta

from paurubot.api.routes.admin.commerce import old_receipt
from paurubot.db.base import utcnow
from paurubot.db.models import Payment, PaymentStatus


def test_age_and_claim() -> None:
    p = Payment(
        provider="card",
        status=PaymentStatus.VERIFYING,
        receipt_file_id="photo",
        meta={"receipt_at": (utcnow() - timedelta(hours=30)).isoformat()},
    )
    assert old_receipt(p, 24)
    assert not old_receipt(p, 48)
    p.claim_token = "busy"
    assert not old_receipt(p, 24)
    p.claim_token = None
    p.status = PaymentStatus.PAID
    assert not old_receipt(p, 24)
