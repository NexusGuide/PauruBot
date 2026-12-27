"""Dashboard (ADM-01) and the staff inbox (ADM-02)."""

from __future__ import annotations

import os
import shutil
from datetime import UTC, datetime, timedelta
from typing import Annotated, Any, Literal

from fastapi import APIRouter, Depends, HTTPException, Query
from pydantic import BaseModel
from sqlalchemy import Date, cast, func, select
from sqlalchemy.dialects.postgresql import insert

from paurubot.api.deps import DB, StaffContext, require
from paurubot.db.models import (
    ApplicationStatus,
    CancellationRequest,
    Category,
    Customer,
    InboxDismissal,
    Job,
    JobStatus,
    Order,
    OrderStatus,
    Panel,
    Payment,
    PaymentStatus,
    Plan,
    ResellerApplication,
    Service,
    ServiceStatus,
    Ticket,
    TicketStatus,
)

router = APIRouter(prefix="/api/admin", tags=["admin"])


def _host_metrics() -> dict[str, Any]:
    """Lightweight stdlib host load, RAM and disk snapshot for the admin dashboard."""
    cpu_load: float | None = None
    ram_percent: float | None = None
    disk_percent: float | None = None
    try:
        load1 = os.getloadavg()[0]
        cores = os.cpu_count() or 1
        cpu_load = round(min(100.0, (load1 / cores) * 100.0), 1)
    except (AttributeError, OSError):
        cpu_load = None
    try:
        mem: dict[str, int] = {}
        with open("/proc/meminfo", encoding="utf-8") as fh:
            for line in fh:
                parts = line.split(":")
                if len(parts) == 2 and parts[0] in {"MemTotal", "MemAvailable"}:
                    mem[parts[0]] = int(parts[1].strip().split()[0])
        if mem.get("MemTotal"):
            used = mem["MemTotal"] - mem.get("MemAvailable", 0)
            ram_percent = round(max(0.0, min(100.0, (used / mem["MemTotal"]) * 100.0)), 1)
    except (OSError, ValueError):
        ram_percent = None
    try:
        usage = shutil.disk_usage("/")
        if usage.total > 0:
            disk_percent = round((usage.used / usage.total) * 100.0, 1)
    except OSError:
        disk_percent = None
    return {
        "cpu_percent": cpu_load,
        "ram_percent": ram_percent,
        "disk_percent": disk_percent,
    }


Viewer = Annotated[StaffContext, Depends(require("dashboard.view"))]


@router.get("/dashboard")
async def dashboard(
    ctx: Viewer, db: DB, range_: str = Query("30d", alias="range"), badges: bool = False
) -> dict[str, Any]:
    shop = ctx.shop_id
    now = datetime.now(UTC)
    day, week, month = now - timedelta(days=1), now - timedelta(days=7), now - timedelta(days=30)

    async def count(stmt: Any) -> int:
        return int(await db.scalar(stmt) or 0)

    # Navigation never needs revenue, host metrics, or a full panel list.
    if badges:
        if ctx.scoped:
            return {}
        counts: dict[str, Any] = {}
        if ctx.can("payments.read"):
            counts["pending_receipts"] = await count(
                select(func.count(Payment.id)).where(
                    Payment.shop_id == shop, Payment.status == PaymentStatus.VERIFYING
                )
            )
        if ctx.can("tickets.read"):
            counts["open_tickets"] = await count(
                select(func.count(Ticket.id)).where(
                    Ticket.shop_id == shop, Ticket.status == TicketStatus.OPEN
                )
            )
        return counts

    if ctx.scoped:
        # Resellers see their own numbers only; shop-wide figures stay private.
        from paurubot.api.admin_common import reseller_profile, reseller_scope
        from paurubot.ledger.accounts import wallet_balance

        scope = await reseller_scope(db, ctx) or []
        profile = await reseller_profile(db, ctx)
        scoped_data: dict[str, Any] = {
            "active_services": await count(
                select(func.count(Service.id)).where(
                    Service.shop_id == shop,
                    Service.customer_id.in_(scope),
                    Service.status == ServiceStatus.ACTIVE,
                )
            ),
            "orders_month": await count(
                select(func.count(Order.id)).where(
                    Order.shop_id == shop,
                    Order.customer_id.in_(scope),
                    Order.status == OrderStatus.COMPLETED,
                    Order.completed_at >= month,
                )
            ),
            "spent_month": await count(
                select(func.coalesce(func.sum(Order.amount), 0)).where(
                    Order.shop_id == shop,
                    Order.customer_id.in_(scope),
                    Order.status == OrderStatus.COMPLETED,
                    Order.completed_at >= month,
                )
            ),
        }
        if profile is not None:
            scoped_data["reseller"] = {
                "balance": await wallet_balance(db, profile.shop_id, profile.customer_id),
                "billing_mode": profile.billing_mode,
                "debt": profile.billing_debt,
                "credit_limit": profile.credit_limit,
                "suspended": profile.suspended_at is not None,
                "discount_percent": profile.discount_percent,
                "expires_at": profile.expires_at.isoformat() if profile.expires_at else None,
                "level": 1 if profile.parent_id is None else 2,
                "sub_resellers": len(scope) - 1,
            }
        return scoped_data

    completed = (Order.shop_id == shop, Order.status == OrderStatus.COMPLETED)
    revenue = select(func.coalesce(func.sum(Order.amount), 0)).where(*completed)
    series_rows = await db.execute(
        select(cast(Order.completed_at, Date).label("day"), func.sum(Order.amount), func.count(Order.id))
        .where(*completed, Order.completed_at >= month)
        .group_by("day")
        .order_by("day")
    )
    series = {row[0].isoformat(): {"revenue": int(row[1] or 0), "orders": int(row[2])} for row in series_rows}
    days = [(month + timedelta(days=i + 1)).date().isoformat() for i in range(30)]

    # Charts for the selected window: hourly for a day, daily otherwise, plus the category split.
    spans = {
        "24h": timedelta(hours=24),
        "7d": timedelta(days=7),
        "30d": timedelta(days=30),
        "90d": timedelta(days=90),
    }
    range_key = range_ if range_ in spans else "30d"
    start = now - spans[range_key]
    # Equal elapsed-time buckets. Grouping by calendar date used to discard
    # sales between the rolling window's start and the next midnight.
    step = timedelta(hours=1) if range_key == "24h" else timedelta(days=1)
    slots = spans[range_key] // step
    pattern = "%Y-%m-%dT%H:%M" if range_key == "24h" else "%Y-%m-%d"
    bucket = func.floor(func.extract("epoch", Order.completed_at - start) / step.total_seconds())
    range_rows = await db.execute(
        select(bucket.label("slot"), func.sum(Order.amount), func.count(Order.id))
        .where(*completed, Order.completed_at >= start, Order.completed_at < now)
        .group_by("slot")
    )
    range_series: list[dict[str, Any]] = []
    for i in range(slots):
        label = (start + step * (i + 1)).strftime(pattern)
        range_series.append({"bucket": label, "revenue": 0, "orders": 0})
    for slot, amount, orders in range_rows:
        point = range_series[int(slot)]
        point["revenue"] = int(amount or 0)
        point["orders"] = int(orders)
    previous = await count(
        revenue.where(Order.completed_at >= start - spans[range_key], Order.completed_at < start)
    )
    category_rows = await db.execute(
        select(func.coalesce(Category.title, "—"), func.sum(Order.amount), func.count(Order.id))
        .select_from(Order)
        .outerjoin(Plan, Plan.id == Order.plan_id)
        .outerjoin(Category, Category.id == Plan.category_id)
        .where(*completed, Order.completed_at >= start, Order.completed_at < now)
        .group_by(Category.title)
        .order_by(func.sum(Order.amount).desc())
    )
    categories = [
        {"name": str(row[0]), "revenue": int(row[1] or 0), "orders": int(row[2])} for row in category_rows
    ]
    panels = await db.scalars(select(Panel).where(Panel.shop_id == shop).order_by(Panel.id))
    data: dict[str, Any] = {
        "customers": await count(
            select(func.count(Customer.id)).where(Customer.shop_id == shop, Customer.telegram_id > 0)
        ),
        "customers_today": await count(
            select(func.count(Customer.id)).where(
                Customer.shop_id == shop, Customer.telegram_id > 0, Customer.created_at >= day
            )
        ),
        "active_services": await count(
            select(func.count(Service.id)).where(
                Service.shop_id == shop, Service.status == ServiceStatus.ACTIVE
            )
        ),
        "revenue_today": await count(revenue.where(Order.completed_at >= day)),
        "revenue_week": await count(revenue.where(Order.completed_at >= week)),
        "revenue_month": await count(revenue.where(Order.completed_at >= month)),
        "orders_month": await count(
            select(func.count(Order.id)).where(*completed, Order.completed_at >= month)
        ),
        "pending_receipts": await count(
            select(func.count(Payment.id)).where(
                Payment.shop_id == shop, Payment.status == PaymentStatus.VERIFYING
            )
        ),
        "open_tickets": await count(
            select(func.count(Ticket.id)).where(Ticket.shop_id == shop, Ticket.status == TicketStatus.OPEN)
        ),
        "series": [{"day": d, **series.get(d, {"revenue": 0, "orders": 0})} for d in days],
        "range": range_key,
        "previous_revenue": previous,
        "range_series": range_series,
        "categories": categories,
        "panels": [
            {
                "id": p.id,
                "name": p.name,
                "kind": p.kind.value,
                "active": p.is_active,
                "healthy": p.is_healthy,
                "checked_at": p.health_checked_at.isoformat() if p.health_checked_at else None,
            }
            for p in panels
        ],
        "host": _host_metrics(),
    }
    return data


@router.get("/readiness")
async def readiness(ctx: Viewer, db: DB) -> dict[str, Any]:
    """A short, honest checklist of what still stops this shop from selling (Foxima parity)."""
    from paurubot.config import get_settings
    from paurubot.core import settings as shop_settings
    from paurubot.payments import engine

    if ctx.scoped:
        raise HTTPException(status_code=403, detail="forbidden")

    cfg = await shop_settings.load(db, ctx.shop_id)
    bot_ok = bool(get_settings().bot_token.get_secret_value())
    panels_ok = bool(
        await db.scalar(
            select(func.count(Panel.id)).where(
                Panel.shop_id == ctx.shop_id,
                Panel.is_active.is_(True),
                Panel.is_healthy.is_not(False),
            )
        )
    )
    plans_ok = bool(
        await db.scalar(
            select(func.count(Plan.id)).where(Plan.shop_id == ctx.shop_id, Plan.is_active.is_(True))
        )
    )
    methods = await engine.available(db, ctx.shop_id)
    support_ok = bool(str(cfg.get("support_username") or "").strip())
    terms_ok = int(cfg.get("terms_version") or 0) > 0 if cfg.get("terms_required") else True
    checks = [
        {"key": "bot", "ok": bot_ok, "to": "/settings"},
        {"key": "panels", "ok": panels_ok, "to": "/panels"},
        {"key": "plans", "ok": plans_ok, "to": "/catalog"},
        {"key": "payments", "ok": bool(methods), "to": "/settings"},
        {"key": "support", "ok": support_ok, "to": "/settings"},
        {"key": "terms", "ok": terms_ok, "to": "/settings"},
    ]
    return {"ready": all(item["ok"] for item in checks), "checks": checks}


InboxType = Literal["payment", "ticket", "order", "job", "application", "cancellation"]


@router.get("/inbox")
async def inbox(ctx: Viewer, db: DB) -> dict[str, Any]:
    if ctx.scoped:
        return {"items": []}
    shop = ctx.shop_id
    dismissed = {
        (row.item_type, row.item_id)
        for row in await db.scalars(select(InboxDismissal).where(InboxDismissal.staff_id == ctx.staff.id))
    }
    items: list[dict[str, Any]] = []
    if ctx.can("payments.review"):
        for p in await db.scalars(
            select(Payment)
            .where(Payment.shop_id == shop, Payment.status == PaymentStatus.VERIFYING)
            .order_by(Payment.id)
            .limit(50)
        ):
            items.append(
                {
                    "type": "payment",
                    "id": p.id,
                    "amount": p.amount,
                    "customer": p.customer.staff_label,
                    "duplicate_of": p.duplicate_of_id,
                    "at": p.updated_at.isoformat(),
                }
            )
    if ctx.can("tickets.reply"):
        for ticket in await db.scalars(
            select(Ticket)
            .where(Ticket.shop_id == shop, Ticket.status == TicketStatus.OPEN)
            .order_by(Ticket.updated_at)
            .limit(50)
        ):
            items.append(
                {
                    "type": "ticket",
                    "id": ticket.id,
                    "subject": ticket.subject,
                    "at": ticket.updated_at.isoformat(),
                }
            )
    if ctx.can("orders.read"):
        since = datetime.now(UTC) - timedelta(days=7)
        for order in await db.scalars(
            select(Order)
            .where(
                Order.shop_id == shop,
                Order.status.in_([OrderStatus.FAILED, OrderStatus.REFUNDED]),
                Order.updated_at >= since,
            )
            .order_by(Order.id.desc())
            .limit(50)
        ):
            items.append(
                {
                    "type": "order",
                    "id": order.id,
                    "amount": order.amount,
                    "error": order.error,
                    "at": order.updated_at.isoformat(),
                }
            )
    if ctx.can("settings.read"):
        for job in await db.scalars(
            select(Job)
            .where(Job.shop_id == shop, Job.status == JobStatus.DEAD)
            .order_by(Job.id.desc())
            .limit(50)
        ):
            items.append(
                {
                    "type": "job",
                    "id": job.id,
                    "kind": f"{job.queue}/{job.kind}",
                    "error": job.last_error,
                    "at": job.updated_at.isoformat(),
                }
            )
    if ctx.can("resellers.manage"):
        for app in await db.scalars(
            select(ResellerApplication).where(
                ResellerApplication.shop_id == shop, ResellerApplication.status == ApplicationStatus.PENDING
            )
        ):
            items.append({"type": "application", "id": app.id, "at": app.created_at.isoformat()})
    if ctx.can("services.read"):
        cancel_rows = (
            await db.execute(
                select(CancellationRequest, Customer, Service)
                .join(Customer, Customer.id == CancellationRequest.customer_id)
                .join(Service, Service.id == CancellationRequest.service_id)
                .where(
                    CancellationRequest.shop_id == shop,
                    CancellationRequest.status == "pending",
                )
                .order_by(CancellationRequest.id)
                .limit(50)
            )
        ).all()
        for req, customer, service in cancel_rows:
            items.append(
                {
                    "type": "cancellation",
                    "id": req.id,
                    "service_id": req.service_id,
                    "customer": customer.staff_label,
                    "subject": service.label or service.panel_username,
                    "amount": int(req.quoted_refund or 0),
                    "error": req.reason,
                    "at": req.created_at.isoformat(),
                }
            )
    items = [i for i in items if (i["type"], i["id"]) not in dismissed]
    items.sort(key=lambda i: i["at"])
    return {"items": items}


class Dismiss(BaseModel):
    type: InboxType
    id: int


@router.post("/inbox/reset")
async def reset_dismissed(ctx: Viewer, db: DB) -> dict[str, int]:
    """Bring back every inbox item this staff member dismissed."""
    from sqlalchemy import delete

    result = await db.execute(delete(InboxDismissal).where(InboxDismissal.staff_id == ctx.staff.id))
    return {"restored": int(getattr(result, "rowcount", 0) or 0)}


@router.post("/inbox/dismiss")
async def dismiss(body: Dismiss, ctx: Viewer, db: DB) -> dict[str, bool]:
    await db.execute(
        insert(InboxDismissal)
        .values(staff_id=ctx.staff.id, item_type=body.type, item_id=body.id, created_at=datetime.now(UTC))
        .on_conflict_do_nothing(index_elements=["staff_id", "item_type", "item_id"])
    )
    return {"ok": True}
