from datetime import timedelta

from paurubot.core.incidents import board
from paurubot.db.base import utcnow
from paurubot.db.models import Service, Ticket, TicketStatus
from tests import factories


async def make_reports(db):  # type: ignore[no-untyped-def]
    shop = await factories.shop(db)
    panel = await factories.panel(db, shop)
    c = await factories.customer(db, shop)
    service = Service(shop_id=shop.id, customer_id=c.id, panel_id=panel.id, panel_username="sample")
    db.add(service)
    await db.flush()
    for age, down in [(23, True), (2, True), (1, True), (0, False)]:
        db.add(
            Ticket(
                shop_id=shop.id,
                customer_id=c.id,
                service_id=service.id,
                source="report",
                subject="offline",
                service_context={"panel_down": down},
                created_at=utcnow() - timedelta(hours=age),
            )
        )
    await db.flush()
    return shop


async def test_groups(session):  # type: ignore[no-untyped-def]
    shop = await make_reports(session)
    groups = await board(session, shop.id)
    assert [len(g.tickets) for g in groups] == [2, 1]
    assert await board(session, shop.id + 100) == []
    row = await session.get(Ticket, groups[0].tickets[0])
    row.status = TicketStatus.CLOSED
    await session.flush()
    assert len((await board(session, shop.id))[0].tickets) == 1
