"""Group unresolved customer outage reports by panel and gaps longer than six hours."""

from dataclasses import dataclass
from datetime import datetime, timedelta

from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.models import Service, Ticket, TicketStatus


@dataclass
class Incident:
    panel: int
    latest: datetime
    tickets: list[int]


async def board(db: AsyncSession, shop_id: int) -> list[Incident]:
    rows = await db.execute(
        select(Service.panel_id, Ticket.created_at, Ticket.id)
        .join(Service, Service.id == Ticket.service_id)
        .where(
            Ticket.shop_id == shop_id,
            Ticket.source == "report",
            Ticket.status != TicketStatus.CLOSED,
            Service.shop_id == shop_id,
            Service.customer_id == Ticket.customer_id,
            Ticket.service_context["panel_down"].as_boolean().is_(True),
        )
        .order_by(Service.panel_id, Ticket.created_at, Ticket.id)
    )
    groups: list[Incident] = []
    for panel, stamp, key in rows:
        if not groups or panel != groups[-1].panel or stamp - groups[-1].latest > timedelta(hours=6):
            groups.append(Incident(panel, stamp, []))
        groups[-1].tickets.append(key)
        groups[-1].latest = stamp
    return sorted(groups, key=lambda g: g.latest, reverse=True)
