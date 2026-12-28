from datetime import timedelta
from typing import Any

from sqlalchemy import func, select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core.orders import can_change
from paurubot.db.base import utcnow
from paurubot.db.models import (
    Customer,
    Job,
    JobStatus,
    LedgerJournal,
    Order,
    OrderKind,
    OrderStatus,
    Service,
    ServiceStatus,
)
from paurubot.native import core as native
from paurubot.panels import GB
from paurubot.worker import queue


async def issue(db: AsyncSession, o: Order, c: Customer, cfg: dict[str, Any]) -> None:
    gb = int(cfg.get("sale_gift_gb") or 0)
    days = int(cfg.get("sale_gift_days") or 0)
    if not (gb or days) or c.is_banned or c.is_reseller or c.shop_id != o.shop_id or c.id != o.customer_id:
        return
    if o.kind != OrderKind.PURCHASE and not (o.kind == OrderKind.RENEW and cfg.get("sale_gift_renew")):
        return
    if (
        o.status != OrderStatus.COMPLETED
        or o.amount < max(1, int(cfg.get("sale_gift_min") or 0))
        or (o.params or {}).get("sale_gift")
    ):
        return
    if not await db.scalar(
        select(LedgerJournal.id).where(
            LedgerJournal.shop_id == o.shop_id, LedgerJournal.idempotency_key == f"order:{o.id}:charge"
        )
    ):
        return
    now = utcnow()
    shop_cap = int(cfg.get("sale_gift_shop_cap") or 0)
    if shop_cap:
        from paurubot.core.shops import lock_shop

        await lock_shop(db, c.shop_id)
        await db.flush()
        issued = await db.scalar(
            select(func.count(Order.id)).where(
                Order.shop_id == c.shop_id,
                Order.params["sale_gift"]["month"].as_string() == now.strftime("%Y-%m"),
            )
        )
        if (issued or 0) >= shop_cap:
            return
    cap = int(cfg.get("sale_gift_cap") or 0)
    if cap:
        await db.scalar(select(Customer.id).where(Customer.id == c.id).with_for_update())
        await db.flush()
        count = await db.scalar(
            select(func.count(Order.id)).where(
                Order.customer_id == c.id,
                Order.shop_id == c.shop_id,
                Order.params["sale_gift"]["month"].as_string() == now.strftime("%Y-%m"),
            )
        )
        if (count or 0) >= cap:
            return
    mode = "days" if days and (not gb or cfg.get("sale_gift_days_first")) else "gb"
    valid = int(cfg.get("sale_gift_valid") or 0)
    o.params = {
        **(o.params or {}),
        "sale_gift": {
            "mode": mode,
            "value": days if mode == "days" else gb,
            "month": now.strftime("%Y-%m"),
            "until": int((now + timedelta(days=valid)).timestamp()) if valid else 0,
        },
    }


def available(o: Order) -> bool:
    g = (o.params or {}).get("sale_gift")
    if native is not None and g and o.status == OrderStatus.COMPLETED:
        return bool(
            native.flow_gift_available(
                True, bool(g.get("target")), 0 if g.get("target") else g["until"] or 0, utcnow().timestamp()
            )
        )
    return bool(
        o.status == OrderStatus.COMPLETED
        and g
        and not g.get("target")
        and (not g["until"] or g["until"] > utcnow().timestamp())
    )


def target(s: Service, g: dict[str, Any]) -> dict[str, Any] | None:
    if (
        s.status != ServiceStatus.ACTIVE
        or s.is_trial
        or not s.panel
        or not s.panel.is_active
        or not can_change(s, "gift")
    ):
        return None
    if g["mode"] == "days":
        if not s.expire_at or s.expire_at <= utcnow():
            return None
        return dict(
            mode="days",
            expected=s.expire_at.isoformat(),
            target=(s.expire_at + timedelta(days=g["value"])).isoformat(),
        )
    if not s.data_limit:
        return None
    return dict(mode="gb", expected=s.data_limit, target=s.data_limit + GB * g["value"])


async def claim(db: AsyncSession, c: Customer, oid: int, sid: int) -> bool:
    if c.is_banned:
        return False
    o = await db.scalar(
        select(Order)
        .where(Order.id == oid, Order.customer_id == c.id, Order.shop_id == c.shop_id)
        .with_for_update()
        .execution_options(populate_existing=True)
    )
    if not o or not available(o):
        return False
    s = await db.scalar(
        select(Service)
        .where(Service.id == sid, Service.customer_id == c.id, Service.shop_id == c.shop_id)
        .with_for_update()
        .execution_options(populate_existing=True)
    )
    if not s:
        return False
    g = o.params["sale_gift"]
    value = target(s, g)
    if not value:
        return False
    if await db.scalar(
        select(Job.id).where(
            Job.shop_id == c.shop_id,
            Job.queue == "bulk",
            Job.kind == "service",
            Job.payload["service_id"].as_integer() == sid,
            Job.status.in_([JobStatus.QUEUED, JobStatus.RUNNING]),
        )
    ):
        return False
    job = await queue.enqueue(
        db,
        "bulk",
        "service",
        {"action": "extend", "service_id": sid, "gift_target": value, "gift_owner": c.id, "gift_order": oid},
        shop_id=c.shop_id,
        dedupe_key=f"sale-gift:{oid}",
        max_attempts=5,
    )
    if not job:
        return False
    o.params = {**o.params, "sale_gift": {**g, "target": sid, "job": job}}
    await db.flush()
    return True
