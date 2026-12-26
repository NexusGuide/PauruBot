"""Run in tests/unit with the project's isolated test DB and Redis."""

from datetime import timedelta
from types import SimpleNamespace

from paurubot.api.routes.webapp import history
from paurubot.core.reports import funnel
from paurubot.db.base import utcnow
from paurubot.db.models import Order, OrderKind, OrderStatus
from paurubot.ledger import wallet
from paurubot.ledger.posting import reverse
from tests import factories


async def test_even_median(session):
    shop = await factories.shop(session)
    now = utcnow()
    for days in (1, 9):
        person = await factories.customer(session, shop)
        person.created_at = now - timedelta(days=10)
        session.add(
            Order(
                shop_id=shop.id,
                customer_id=person.id,
                kind=OrderKind.PURCHASE,
                status=OrderStatus.COMPLETED,
                amount=50000,
                completed_at=person.created_at + timedelta(days=days),
            )
        )
    await session.flush()
    result = await funnel(session, shop.id, now - timedelta(days=11), now)
    assert result["days_to_first"] == 5


async def test_reversal_kind(session):
    shop = await factories.shop(session)
    person = await factories.customer(session, shop)
    await wallet.topup(session, shop.id, person.id, 50000, provider="card", payment_id=111)
    _, journal = (await wallet.history(session, shop.id, person.id))[0]
    await reverse(session, journal.id, idempotency_key="review:void")
    result = await history(SimpleNamespace(session=session, shop=shop, customer=person))
    item = result["items"][0]
    assert item["amount"] == -50000
    assert item["kind"] != "topup"
