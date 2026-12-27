"""Orders and payments, including card receipt review."""

from __future__ import annotations

from datetime import timedelta
from typing import Annotated, Any, Literal

from fastapi import APIRouter, Depends, HTTPException, Query
from fastapi.responses import Response
from pydantic import BaseModel, Field
from sqlalchemy import select

from paurubot.api.admin_common import (
    Page,
    apply_sort,
    owned,
    page_params,
    paginate,
    plain,
    reseller_scope,
    sort_params,
)
from paurubot.api.confirmations import ConfirmFields, challenge, guard
from paurubot.api.deps import DB, StaffContext, require
from paurubot.audit.log import record
from paurubot.db.base import utcnow
from paurubot.db.models import (
    AccountPlan,
    Order,
    OrderKind,
    OrderStatus,
    Panel,
    PanelAccount,
    Payment,
    PaymentStatus,
    Service,
)
from paurubot.notifications import review_sync
from paurubot.payments import engine as payments
from paurubot.payments import voids
from paurubot.worker import queue

router = APIRouter(prefix="/api/admin", tags=["admin"])

ORDER_FIELDS = [
    "id",
    "customer_id",
    "kind",
    "status",
    "plan_id",
    "service_id",
    "base_price",
    "reseller_discount",
    "code_discount",
    "amount",
    "source",
    "error",
    "created_at",
    "paid_at",
    "completed_at",
]
PAYMENT_FIELDS = [
    "id",
    "customer_id",
    "order_id",
    "purpose",
    "provider",
    "status",
    "amount",
    "currency",
    "provider_amount",
    "provider_currency",
    "provider_tx_id",
    "receipt_text",
    "duplicate_of_id",
    "review_note",
    "created_at",
    "paid_at",
    "fulfilled_at",
    "reviewed_at",
    "failure_reason",
]


def payment_view(payment: Payment) -> dict[str, Any]:
    data = plain(payment, PAYMENT_FIELDS)
    data["reviewable"] = payments.awaiting_review(payment)
    data["review_amount"] = payments.disputed_credit(payment)
    data["voidable"] = voids.voidable(payment)
    data["void"] = (payment.meta or {}).get("void")
    return data


ACCOUNT_ORDER_KINDS: tuple[OrderKind, ...] = (
    OrderKind.ACCOUNT_PURCHASE,
    OrderKind.ACCOUNT_RENEW,
    OrderKind.ACCOUNT_GB,
    OrderKind.ACCOUNT_DAYS,
    OrderKind.ACCOUNT_USERS,
)


def _positive_int(value: Any) -> int | None:
    try:
        parsed = int(value)
    except (TypeError, ValueError):
        return None
    return parsed if parsed > 0 else None


def _order_details(order: Order) -> dict[str, int]:
    params = order.params if isinstance(order.params, dict) else {}
    out: dict[str, int] = {}
    if order.kind == OrderKind.ACCOUNT_RENEW:
        raw_renew = params.get("renew")
        renew: dict[str, Any] = raw_renew if isinstance(raw_renew, dict) else {}
        days = _positive_int(renew.get("days"))
        gb = _positive_int(renew.get("gb"))
        if days:
            out["days"] = days
        if gb:
            out["gb"] = gb
        return out
    if order.kind in (OrderKind.ACCOUNT_GB, OrderKind.EXTRA_VOLUME):
        gb = _positive_int(params.get("gb") or params.get("extra_gb"))
        if gb:
            out["gb"] = gb
    elif order.kind in (OrderKind.ACCOUNT_DAYS, OrderKind.EXTRA_DAYS):
        days = _positive_int(params.get("days") or params.get("extra_days"))
        if days:
            out["days"] = days
    elif order.kind == OrderKind.ACCOUNT_USERS:
        users = _positive_int(params.get("users"))
        if users:
            out["users"] = users
    return out


async def enrich_orders(db: Any, orders: list[Order]) -> dict[int, dict[str, Any]]:
    """Resolve plan title, panel account username, service label, and size specs for orders."""
    if not orders:
        return {}
    account_plan_ids: set[int] = set()
    account_ids: set[int] = set()
    service_ids: set[int] = set()
    for order in orders:
        params = order.params if isinstance(order.params, dict) else {}
        ap_id = _positive_int(params.get("account_plan_id"))
        if ap_id:
            account_plan_ids.add(ap_id)
        acc_id = _positive_int(params.get("account_id"))
        if acc_id:
            account_ids.add(acc_id)
        if order.service_id:
            service_ids.add(order.service_id)

    account_plans: dict[int, AccountPlan] = {}
    if account_plan_ids:
        ap_rows = await db.scalars(select(AccountPlan).where(AccountPlan.id.in_(account_plan_ids)))
        account_plans = {row.id: row for row in ap_rows}

    accounts: dict[int, PanelAccount] = {}
    if account_ids:
        acc_rows = await db.scalars(select(PanelAccount).where(PanelAccount.id.in_(account_ids)))
        accounts = {row.id: row for row in acc_rows}

    services: dict[int, Service] = {}
    if service_ids:
        svc_rows = await db.scalars(select(Service).where(Service.id.in_(service_ids)))
        services = {row.id: row for row in svc_rows}

    panel_ids = {ap.panel_id for ap in account_plans.values() if ap.panel_id}
    panels: dict[int, str] = {}
    if panel_ids:
        p_rows = await db.execute(select(Panel.id, Panel.name).where(Panel.id.in_(panel_ids)))
        panels = {int(pid): str(name) for pid, name in p_rows}

    meta: dict[int, dict[str, Any]] = {}
    for order in orders:
        params = order.params if isinstance(order.params, dict) else {}
        ap_id = _positive_int(params.get("account_plan_id"))
        acc_id = _positive_int(params.get("account_id"))
        ap = account_plans.get(ap_id) if ap_id else None
        acc = accounts.get(acc_id) if acc_id else None
        svc = services.get(order.service_id) if order.service_id else None
        plan_title = (
            order.plan.title
            if order.plan
            else (ap.title if ap else (acc.plan.title if acc and acc.plan else None))
        )
        raw_user = params.get("username")
        account_username = acc.username if acc else (str(raw_user) if raw_user else None)
        service_username = (svc.label or svc.panel_username) if svc else None
        panel_name = (
            (acc.panel.name if acc and acc.panel else None)
            or (svc.panel.name if svc and svc.panel else None)
            or (panels.get(ap.panel_id) if ap else None)
        )
        meta[order.id] = {
            "plan": plan_title,
            "account_id": acc.id if acc else acc_id,
            "account_username": account_username,
            "service_username": service_username,
            "panel": panel_name,
            "details": _order_details(order),
        }
    return meta


ORDER_SORT = {"id": Order.id, "amount": Order.amount, "created_at": Order.created_at, "status": Order.status}
PAYMENT_SORT = {
    "id": Payment.id,
    "amount": Payment.amount,
    "created_at": Payment.created_at,
    "status": Payment.status,
}


@router.get("/orders")
async def list_orders(
    ctx: Annotated[StaffContext, Depends(require("orders.read"))],
    db: DB,
    page: Annotated[Page, Depends(page_params)],
    status: OrderStatus | None = None,
    customer_id: int | None = None,
    order_id: int | None = Query(None, alias="id"),
    group: Literal["services", "accounts"] | None = None,
    sort: str | None = Depends(sort_params),
) -> dict[str, Any]:
    stmt = select(Order).where(Order.shop_id == ctx.shop_id)
    if order_id is not None:
        stmt = stmt.where(Order.id == order_id)
    scope = await reseller_scope(db, ctx)
    if scope is not None:
        stmt = stmt.where(Order.customer_id.in_(scope))
    if status is not None:
        stmt = stmt.where(Order.status == status)
    if customer_id:
        stmt = stmt.where(Order.customer_id == customer_id)
    if group == "accounts":
        stmt = stmt.where(Order.kind.in_(ACCOUNT_ORDER_KINDS))
    elif group == "services":
        stmt = stmt.where(Order.kind.not_in(ACCOUNT_ORDER_KINDS))
    rows, total = await paginate(db, apply_sort(stmt, sort, ORDER_SORT, Order.id), page)
    meta = await enrich_orders(db, rows)
    items = []
    for order in rows:
        data = plain(order, ORDER_FIELDS)
        data["customer"] = order.customer.staff_label
        data.update(meta[order.id])
        items.append(data)
    return {"items": items, "total": total}


@router.get("/payments")
async def list_payments(
    ctx: Annotated[StaffContext, Depends(require("payments.read"))],
    db: DB,
    page: Annotated[Page, Depends(page_params)],
    status: PaymentStatus | None = None,
    provider: str | None = None,
    customer_id: int | None = None,
    payment_id: int | None = Query(None, alias="id"),
    sort: str | None = Depends(sort_params),
) -> dict[str, Any]:
    stmt = select(Payment).where(Payment.shop_id == ctx.shop_id)
    if payment_id is not None:
        stmt = stmt.where(Payment.id == payment_id)
    if status is not None:
        stmt = stmt.where(Payment.status == status)
    if provider:
        stmt = stmt.where(Payment.provider == provider)
    if customer_id:
        stmt = stmt.where(Payment.customer_id == customer_id)
    rows, total = await paginate(db, apply_sort(stmt, sort, PAYMENT_SORT, Payment.id), page)
    items = []
    for payment in rows:
        data = payment_view(payment)
        data["customer"] = payment.customer.staff_label
        data["has_receipt"] = bool(payment.receipt_file_id)
        items.append(data)
    return {"items": items, "total": total}


async def receipt_matches(db: DB, source: Payment, minutes: int) -> list[dict[str, Any]]:
    now = utcnow()
    rows = await db.scalars(
        select(Payment)
        .where(
            Payment.shop_id == source.shop_id,
            Payment.id != source.id,
            Payment.amount == source.amount,
            Payment.currency == source.currency,
            Payment.status.in_([PaymentStatus.PENDING, PaymentStatus.VERIFYING]),
            Payment.created_at.between(now - timedelta(minutes=minutes), now),
            (Payment.expires_at.is_(None) | (Payment.expires_at > now)),
        )
        .order_by(Payment.created_at.desc(), Payment.id.desc())
        .limit(20)
    )
    return [
        {"id": p.id, "customer": p.customer.staff_label, "created_at": p.created_at, "provider": p.provider}
        for p in rows
    ]


@router.get("/payments/{payment_id}/matches")
async def payment_matches(
    payment_id: int,
    ctx: Annotated[StaffContext, Depends(require("payments.read"))],
    db: DB,
    minutes: Annotated[int, Query(ge=1, le=1440)] = 120,
) -> dict[str, Any]:
    source = await owned(db, Payment, payment_id, ctx)
    return {"items": await receipt_matches(db, source, minutes)}


@router.get("/payments/{payment_id}/receipt")
async def receipt_image(
    payment_id: int, ctx: Annotated[StaffContext, Depends(require("payments.read"))], db: DB
) -> Response:
    payment = await owned(db, Payment, payment_id, ctx)
    if not payment.receipt_file_id:
        raise HTTPException(status_code=404, detail="no_receipt")
    from paurubot.notifications.telegram import bot_for

    bot = await bot_for(payment.shop_id)
    if bot is None:
        raise HTTPException(status_code=502, detail="telegram_unavailable")
    try:
        data = await bot.download(payment.receipt_file_id)
    except Exception as exc:
        raise HTTPException(status_code=502, detail="telegram_unavailable") from exc
    body = data.read() if data else b""
    return Response(body, media_type="image/jpeg", headers={"Cache-Control": "private, max-age=3600"})


@router.post("/payments/{payment_id}/approve")
async def approve(
    payment_id: int, ctx: Annotated[StaffContext, Depends(require("payments.review"))], db: DB
) -> dict[str, Any]:
    payment = await owned(db, Payment, payment_id, ctx)
    if not payments.manually_reviewable(payment):
        raise HTTPException(status_code=400, detail="not_manual")
    if not await payments.approve_manual(db, payment.id, ctx.staff.id):
        raise HTTPException(status_code=409, detail="payment_already_reviewed")
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="payment.approved",
        entity="payment",
        entity_id=payment.id,
    )
    await review_sync.announce(db, payment.id, ctx.shop_id, "approved", review_sync.label(ctx.staff))
    await db.commit()
    result = await payments.fulfill_one(db, payment.id)
    await db.refresh(payment)
    return {"payment": payment_view(payment), "order_settled": bool(result and result.order_settled)}


class RejectBody(BaseModel):
    reason: str = Field(default="", max_length=200)


@router.post("/payments/{payment_id}/reject")
async def reject(
    payment_id: int,
    body: RejectBody,
    ctx: Annotated[StaffContext, Depends(require("payments.review"))],
    db: DB,
) -> dict[str, Any]:
    payment = await owned(db, Payment, payment_id, ctx)
    if not await payments.reject(db, payment.id, staff_id=ctx.staff.id, note=body.reason):
        raise HTTPException(status_code=409, detail="payment_already_reviewed")
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="payment.rejected",
        entity="payment",
        entity_id=payment.id,
        after={"reason": body.reason},
    )
    await queue.enqueue(
        db,
        "notify",
        "payment_rejected",
        {"payment_id": payment.id, "reason": body.reason},
        shop_id=ctx.shop_id,
    )
    await review_sync.announce(db, payment.id, ctx.shop_id, "rejected", review_sync.label(ctx.staff))
    await db.refresh(payment)
    return {"payment": payment_view(payment)}


class VoidBody(ConfirmFields):
    reason: str = Field(pattern=r"^(fake_receipt|wrong_amount|duplicate|mistake|other)$")
    note: str = Field(default="", max_length=200)
    block_card: bool = False


@router.post("/payments/{payment_id}/confirm-void")
async def confirm_void(
    payment_id: int, ctx: Annotated[StaffContext, Depends(require("payments.refund"))], db: DB
) -> dict[str, Any]:
    """Step one of a void (REF-01): type the amount to confirm, like a large refund."""
    payment = await owned(db, Payment, payment_id, ctx)
    if not voids.voidable(payment):
        raise HTTPException(status_code=409, detail="void_not_voidable")
    return {**await challenge(ctx, "payment.void", payment.id, str(payment.amount)), "required": True}


@router.post("/payments/{payment_id}/void")
async def void_payment(
    payment_id: int,
    body: VoidBody,
    ctx: Annotated[StaffContext, Depends(require("payments.refund"))],
    db: DB,
) -> dict[str, Any]:
    """Take back what a mistakenly approved payment gave (REF-01)."""
    payment = await owned(db, Payment, payment_id, ctx)
    await guard(db, ctx, "payment.void", payment.id, str(payment.amount), body)
    try:
        result = await voids.void(
            db,
            payment.id,
            shop_id=ctx.shop_id,
            actor=ctx.actor,
            reason=body.reason,
            note=body.note,
            block_card=body.block_card,
        )
    except voids.VoidError as exc:
        raise HTTPException(status_code=409, detail=exc.key) from exc
    await db.commit()
    await db.refresh(payment)
    return {
        "payment": payment_view(payment),
        "order_id": result.order.id if result.order else None,
        "service_id": result.service_id,
        "kept": result.kept,
    }


def _refundable(order: Order) -> bool:
    return order.status in {OrderStatus.COMPLETED, OrderStatus.FAILED} and order.amount > 0


async def _large_refund(db: DB, ctx: StaffContext, order: Order) -> bool:
    from paurubot.core import settings as shop_settings

    floor = await shop_settings.get(db, ctx.shop_id, "typed_confirm_refund_min")
    return floor is not None and order.amount >= int(floor)


@router.post("/orders/{order_id}/confirm-refund")
async def confirm_refund(
    order_id: int, ctx: Annotated[StaffContext, Depends(require("payments.refund"))], db: DB
) -> dict[str, Any]:
    """Step one of a large refund (F-22): type the amount to confirm."""
    order = await owned(db, Order, order_id, ctx)
    if not _refundable(order):
        raise HTTPException(status_code=409, detail="not_refundable")
    return {
        **await challenge(ctx, "order.refund", order.id, str(order.amount)),
        "required": await _large_refund(db, ctx, order),
    }


class RefundBody(ConfirmFields):
    pass


@router.post("/orders/{order_id}/refund")
async def refund_order(
    order_id: int,
    ctx: Annotated[StaffContext, Depends(require("payments.refund"))],
    db: DB,
    body: RefundBody | None = None,
) -> dict[str, Any]:
    """Return a completed or failed order's money to the wallet (NEW-04). The service is not touched."""
    order = await owned(db, Order, order_id, ctx)
    if not _refundable(order):
        raise HTTPException(status_code=409, detail="not_refundable")
    if await _large_refund(db, ctx, order):
        await guard(db, ctx, "order.refund", order.id, str(order.amount), body)
    from paurubot.ledger import wallet

    await wallet.refund(
        db, order.shop_id, order.customer_id, order.amount, order_id=order.id, actor=f"staff:{ctx.staff.id}"
    )
    order.status = OrderStatus.REFUNDED
    from paurubot.core.sale_points import reverse

    await reverse(db, order)
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="order.refund",
        entity="order",
        entity_id=order.id,
        after={"amount": order.amount},
    )
    await queue.enqueue(
        db,
        "notify",
        "wallet_adjusted",
        {"customer_id": order.customer_id, "delta": order.amount},
        shop_id=ctx.shop_id,
    )
    return {"order": plain(order, ORDER_FIELDS)}


# --- settlements (PAY-03) ----------------------------------------------------------


class SettlementBody(BaseModel):
    provider: str = Field(min_length=2, max_length=32, pattern=r"^[a-z0-9_]+$")
    amount: int = Field(ge=1, le=10**12)
    reference: str | None = Field(default=None, max_length=128)
    note: str | None = Field(default=None, max_length=255)


@router.get("/settlements")
async def settlements_view(
    ctx: Annotated[StaffContext, Depends(require("reports.read"))], db: DB
) -> dict[str, Any]:
    if ctx.scoped:
        raise HTTPException(status_code=403, detail="forbidden")
    from paurubot.core import settlements

    rows = await settlements.history(db, ctx.shop_id)
    return {
        "balances": [
            {
                "provider": b.provider,
                "collected": b.collected,
                "settled": b.settled,
                "outstanding": b.outstanding,
            }
            for b in await settlements.balances(db, ctx.shop_id)
        ],
        "items": [
            plain(r, ["id", "provider", "amount", "reference", "note", "staff_id", "created_at"])
            for r in rows
        ],
    }


@router.post("/settlements")
async def record_settlement(
    body: SettlementBody, ctx: Annotated[StaffContext, Depends(require("payments.refund"))], db: DB
) -> dict[str, Any]:
    from paurubot.core import settlements
    from paurubot.payments.engine import PROVIDERS

    if body.provider not in PROVIDERS:
        raise HTTPException(status_code=422, detail="unknown_provider")
    row = await settlements.record(
        db,
        ctx.shop_id,
        provider=body.provider,
        amount=body.amount,
        reference=body.reference,
        note=body.note,
        staff_id=ctx.staff.id,
    )
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="settlement.record",
        entity="settlement",
        entity_id=row.id,
        after=body.model_dump(),
    )
    return {"id": row.id}


# --- stuck orders (ClockBot parity) -------------------------------------------------


STUCK_AFTER_MINUTES = 15
_STUCK = [OrderStatus.PAID, OrderStatus.PROVISIONING]


def _waiting(order: Order) -> bool:
    """A renewal paid during an active period that waits for its end date (SVC-02): not stuck."""
    from datetime import datetime

    from paurubot.db.base import utcnow

    params = order.params or {}
    if order.status != OrderStatus.PAID or not params.get("queued") or not params.get("queued_until"):
        return False
    try:
        until = datetime.fromisoformat(str(params["queued_until"]))
    except ValueError:
        return False
    return until > utcnow()


@router.get("/stuck-orders")
async def stuck_orders(
    ctx: Annotated[StaffContext, Depends(require("orders.read"))], db: DB
) -> dict[str, Any]:
    """Paid orders still not delivered after a while, and failed ones not yet refunded."""
    from datetime import timedelta

    from paurubot.db.base import utcnow

    if ctx.scoped:
        raise HTTPException(status_code=403, detail="forbidden")
    since = utcnow() - timedelta(minutes=STUCK_AFTER_MINUTES)
    rows = await db.scalars(
        select(Order)
        .where(
            Order.shop_id == ctx.shop_id,
            ((Order.status.in_(_STUCK)) & (Order.updated_at < since)) | (Order.status == OrderStatus.FAILED),
        )
        .order_by(Order.id.desc())
        .limit(400)
    )
    items = [plain(order, ORDER_FIELDS) for order in rows if not _waiting(order)]
    return {"items": items[:200]}


@router.post("/orders/{order_id}/retry")
async def retry_order(
    order_id: int, ctx: Annotated[StaffContext, Depends(require("services.write"))], db: DB
) -> dict[str, Any]:
    """Run a stuck order's delivery again; the same job, so it can never deliver twice."""
    from paurubot.provisioning.lifecycle import _resume

    order = await owned(db, Order, order_id, ctx)
    if order.status not in _STUCK or _waiting(order):
        raise HTTPException(status_code=409, detail="not_stuck")
    await _resume(db, order)
    await record(
        db, shop_id=ctx.shop_id, actor=ctx.actor, action="order.retry", entity="order", entity_id=order.id
    )
    await db.commit()
    return {"order": plain(order, ORDER_FIELDS)}


class DeliveredBody(BaseModel):
    note: str = Field(min_length=1, max_length=255)


@router.post("/orders/{order_id}/mark-delivered")
async def mark_delivered(
    order_id: int,
    body: DeliveredBody,
    ctx: Annotated[StaffContext, Depends(require("services.write"))],
    db: DB,
) -> dict[str, Any]:
    """Staff delivered this order by hand: it is closed as delivered, no money moves."""
    order = await owned(db, Order, order_id, ctx)
    if order.status not in {*_STUCK, OrderStatus.FAILED} or _waiting(order):
        raise HTTPException(status_code=409, detail="not_stuck")
    before = order.status.value
    order.status = OrderStatus.COMPLETED
    order.params = {**(order.params or {}), "manual_delivery": body.note}
    await record(
        db,
        shop_id=ctx.shop_id,
        actor=ctx.actor,
        action="order.mark_delivered",
        entity="order",
        entity_id=order.id,
        before={"status": before},
        after={"note": body.note},
    )
    await db.commit()
    return {"order": plain(order, ORDER_FIELDS)}


class ReceiptBatch(BaseModel):
    ids: list[int] = Field(min_length=1, max_length=25)
    hours: int = Field(ge=1, le=8760)
    apply: bool = False


def old_receipt(payment: Payment, hours: int) -> bool:
    from datetime import datetime, timedelta

    from paurubot.db.base import utcnow

    if (
        payment.provider != "card"
        or payment.status != PaymentStatus.VERIFYING
        or not payment.receipt_file_id
        or payment.claim_token
        or payment.lease_until
        or payment.paid_at
        or payment.fulfilled_at
        or payment.provider_tx_id
    ):
        return False
    try:
        submitted = datetime.fromisoformat(str((payment.meta or {}).get("receipt_at")))
        return submitted <= utcnow() - timedelta(hours=hours)
    except (ValueError, TypeError):
        return False


@router.post("/payments/batch/old-receipts")
async def old_receipts(
    body: ReceiptBatch, ctx: Annotated[StaffContext, Depends(require("payments.review"))], db: DB
) -> dict[str, list[int]]:
    if ctx.scoped or not ctx.can("payments.read"):
        raise HTTPException(403, "forbidden")
    query = (
        select(Payment).where(Payment.shop_id == ctx.shop_id, Payment.id.in_(body.ids)).order_by(Payment.id)
    )
    if body.apply:
        query = query.with_for_update(skip_locked=True)
    ids = []
    for payment in (await db.scalars(query)).all():
        if old_receipt(payment, body.hours):
            if body.apply:
                await reject(payment.id, RejectBody(reason=""), ctx, db)
            ids.append(payment.id)
    return {"ids": ids}
