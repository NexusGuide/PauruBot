from contextlib import suppress

from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core import orders
from paurubot.db.base import utcnow
from paurubot.db.models import Customer, Order, OrderKind, OrderStatus, Service, ServiceStatus, WheelSpin
from paurubot.native import core as native
from paurubot.worker import queue

KINDS = {"days": OrderKind.EXTRA_DAYS, "volume": OrderKind.EXTRA_VOLUME}


def eligible(s: Service, kind: str) -> bool:
    if (
        s.status != ServiceStatus.ACTIVE
        or s.is_trial
        or s.disabled_reason
        or (s.pause_state or {}).get("until")
    ):
        return False
    if not s.panel or s.panel.shop_id != s.shop_id or not s.panel.is_active or s.panel.national_mode:
        return False
    if s.expire_at and s.expire_at <= utcnow():
        return False
    if kind == "days" and not s.expire_at:
        return False
    if kind == "volume" and not s.data_limit:
        return False
    return orders.can_change(s, KINDS[kind].value)


async def claim(db: AsyncSession, c: Customer, wid: int, sid: int) -> Order | None:
    if c.is_banned:
        return None
    win = await db.scalar(
        select(WheelSpin)
        .where(WheelSpin.id == wid, WheelSpin.shop_id == c.shop_id, WheelSpin.customer_id == c.id)
        .with_for_update()
        .execution_options(populate_existing=True)
    )
    if (
        not win
        or expired(win)
        or win.kind not in KINDS
        or win.value <= 0
        or (win.delivery or {}).get("order_id")
    ):
        return None
    s = await db.scalar(
        select(Service)
        .where(Service.id == sid, Service.customer_id == c.id, Service.shop_id == c.shop_id)
        .with_for_update()
        .execution_options(populate_existing=True)
    )
    if not s or not eligible(s, win.kind):
        return None
    params = {"wheel_spin": win.id, ("extra_gb" if win.kind == "volume" else "extra_days"): win.value}
    order = Order(
        shop_id=c.shop_id,
        customer_id=c.id,
        kind=KINDS[win.kind],
        service_id=s.id,
        source="wheel",
        params=params,
        amount=0,
        base_price=0,
        paid_at=utcnow(),
        status=OrderStatus.PAID,
    )
    db.add(order)
    await db.flush()
    win.delivery = {**(win.delivery or {}), "order_id": order.id}
    await queue.enqueue(
        db,
        "provision",
        "order",
        {"order_id": order.id},
        shop_id=c.shop_id,
        dedupe_key=f"order:{order.id}:provision",
    )
    await db.flush()
    return order


async def targets(db: AsyncSession, c: Customer, wid: int, after: int = 0) -> list[int]:
    win = await db.scalar(
        select(WheelSpin).where(
            WheelSpin.id == wid, WheelSpin.shop_id == c.shop_id, WheelSpin.customer_id == c.id
        )
    )
    if (
        not win
        or expired(win)
        or c.is_banned
        or win.kind not in KINDS
        or (win.delivery or {}).get("order_id")
    ):
        return []
    ids: list[int] = []
    while len(ids) < 11:
        rows = list(
            await db.scalars(
                select(Service)
                .where(
                    Service.shop_id == c.shop_id,
                    Service.customer_id == c.id,
                    Service.status == ServiceStatus.ACTIVE,
                    Service.id > after,
                )
                .order_by(Service.id)
                .limit(50)
            )
        )
        ids.extend(s.id for s in rows if eligible(s, win.kind))
        if len(rows) < 50:
            break
        after = rows[-1].id
    return ids[:11]


async def history(db: AsyncSession, c: Customer, before: int = 0) -> list[WheelSpin]:
    q = select(WheelSpin).where(
        WheelSpin.customer_id == c.id, WheelSpin.shop_id == c.shop_id, WheelSpin.kind.in_([*KINDS, "service"])
    )
    if before:
        q = q.where(WheelSpin.id < before)
    return list(await db.scalars(q.order_by(WheelSpin.id.desc()).limit(11)))


def expired(win: WheelSpin) -> bool:
    deadline = (win.delivery or {}).get("deadline")
    if native is not None and isinstance(deadline, int):
        with suppress(OverflowError):
            return bool(native.flow_wheel_expired(deadline, int(utcnow().timestamp())))
    return bool(deadline and deadline <= int(utcnow().timestamp()))


async def stats(db: AsyncSession, shop_id: int) -> list[tuple[str, str, int, int]]:
    from sqlalchemy import and_, func

    w = WheelSpin
    rows = await db.execute(
        select(w.kind, Order.status, func.count(w.id), func.sum(w.value))
        .outerjoin(
            Order,
            and_(
                Order.id == w.delivery["order_id"].as_integer(),
                Order.shop_id == w.shop_id,
                Order.customer_id == w.customer_id,
                Order.source == "wheel",
            ),
        )
        .where(w.shop_id == shop_id, w.kind.in_([*KINDS, "service"]))
        .group_by(w.kind, Order.status)
        .order_by(w.kind, Order.status)
    )
    return [(kind, status.value if status else "-", count, value) for kind, status, count, value in rows]
