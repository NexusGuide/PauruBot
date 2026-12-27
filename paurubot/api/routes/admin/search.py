"""Global admin search across customers, services and tickets (Foxima parity)."""

from __future__ import annotations

from typing import Annotated, Any

from fastapi import APIRouter, Depends, Query
from sqlalchemy import String, cast, or_, select

from paurubot.api.deps import DB, StaffContext, require
from paurubot.db.models import Customer, Service, Ticket

router = APIRouter(prefix="/api/admin", tags=["admin"])

Searcher = Annotated[StaffContext, Depends(require("customers.read"))]


@router.get("/search")
async def search(ctx: Searcher, db: DB, q: str = Query(min_length=2, max_length=64)) -> dict[str, Any]:
    """Small grouped result list; a scoped (reseller) staff member sees only their own customers."""
    from paurubot.api.admin_common import reseller_scope

    term = q.strip()
    like = f"%{term}%"
    items: list[dict[str, Any]] = []

    customers_q = (
        select(Customer)
        .where(
            Customer.shop_id == ctx.shop_id,
            Customer.telegram_id > 0,
            or_(
                Customer.first_name.ilike(like),
                Customer.username.ilike(like),
                Customer.phone.ilike(like),
                cast(Customer.telegram_id, String).like(like),
            ),
        )
        .order_by(Customer.id.desc())
        .limit(5)
    )
    scope: list[int] | None = None
    if ctx.scoped:
        scope = await reseller_scope(db, ctx) or []
        customers_q = customers_q.where(Customer.id.in_(scope))
    for row in await db.scalars(customers_q):
        name = row.first_name or (f"@{row.username}" if row.username else str(row.telegram_id))
        items.append(
            {
                "kind": "customer",
                "id": row.id,
                "label": name,
                "sub": f"@{row.username}" if row.username else str(row.telegram_id),
                "to": f"/customers/{row.id}",
            }
        )

    services_q = (
        select(Service, Customer)
        .join(Customer, Customer.id == Service.customer_id)
        .where(
            Service.shop_id == ctx.shop_id,
            Service.status != "deleted",
            or_(Service.panel_username.ilike(like), Service.label.ilike(like)),
        )
        .order_by(Service.id.desc())
        .limit(5)
    )
    if scope is not None:
        services_q = services_q.where(Service.customer_id.in_(scope))
    if ctx.can("services.read"):
        for service, customer in (await db.execute(services_q)).all():
            label = service.label or service.panel_username
            items.append(
                {
                    "kind": "service",
                    "id": service.id,
                    "label": label,
                    "sub": customer.first_name or customer.username or str(customer.telegram_id),
                    "to": f"/customers/{customer.id}",
                }
            )

    tickets_q = (
        select(Ticket)
        .where(Ticket.shop_id == ctx.shop_id, Ticket.subject.ilike(like))
        .order_by(Ticket.id.desc())
        .limit(5)
    )
    if scope is not None:
        tickets_q = tickets_q.where(Ticket.customer_id.in_(scope))
    if ctx.can("tickets.read"):
        for ticket in await db.scalars(tickets_q):
            items.append(
                {
                    "kind": "ticket",
                    "id": ticket.id,
                    "label": ticket.subject,
                    "sub": f"#{ticket.id} · {ticket.status}",
                    "to": f"/tickets/{ticket.id}",
                }
            )
    return {"items": items}
