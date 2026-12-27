from datetime import UTC, datetime, timedelta
from types import SimpleNamespace

import pytest

from paurubot.api.routes.admin.dashboard import dashboard
from paurubot.db.models import Order, OrderKind, OrderStatus, Ticket, TicketStatus
from tests import factories


@pytest.mark.parametrize(("window", "hours", "slots"), [("24h", 24, 24), ("7d", 168, 7), ("90d", 2160, 90)])
async def test_window_preserves_first_partial_bucket(session, window, hours, slots):
    shop = await factories.shop(session)
    customer = await factories.customer(session, shop)
    now = datetime.now(UTC)
    for age, amount in [(hours - 0.01, 100), (1.5, 200), (hours + 1, 50)]:
        session.add(
            Order(
                shop_id=shop.id,
                customer_id=customer.id,
                kind=OrderKind.PURCHASE,
                status=OrderStatus.COMPLETED,
                amount=amount,
                completed_at=now - timedelta(hours=age),
            )
        )
    await session.flush()
    result = await dashboard(SimpleNamespace(shop_id=shop.id, scoped=False), session, window)
    assert len(result["range_series"]) == slots
    assert result["range_series"][0]["revenue"] == 100
    assert sum(p["revenue"] for p in result["range_series"]) == 300
    assert sum(c["revenue"] for c in result["categories"]) == 300
    assert result["previous_revenue"] == 50


@pytest.mark.security
async def test_navigation_counts_follow_shop_permissions(session):
    home = await factories.shop(session)
    other = await factories.shop(session)
    for shop in (home, other):
        customer = await factories.customer(session, shop)
        session.add(
            Ticket(shop_id=shop.id, customer_id=customer.id, subject="Need help", status=TicketStatus.OPEN)
        )
    await session.flush()
    ctx = SimpleNamespace(shop_id=home.id, scoped=False, can=lambda p: p == "tickets.read")
    assert await dashboard(ctx, session, badges=True) == {"open_tickets": 1}
    ctx.scoped = True
    assert await dashboard(ctx, session, badges=True) == {}
