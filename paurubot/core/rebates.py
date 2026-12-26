"""Wallet cashback on paid, fulfilled retail orders. All values in whole toman."""

from typing import Any

from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.models import Customer, LedgerJournal, Order, OrderKind, OrderStatus
from paurubot.ledger import wallet


async def eligible(db: AsyncSession, customer: Customer, order: Order, cfg: dict[str, Any]) -> bool:
    from paurubot.db.base import utcnow

    days = ((order.completed_at or utcnow()) - customer.created_at).days
    maximum = cfg.get("rebate_max_days", 0)
    if days < cfg.get("rebate_min_days", 0) or (maximum and days > maximum):
        return False
    if customer.shop_id != order.shop_id or customer.is_reseller:
        return False
    if cfg.get("rebate_first_only"):
        if order.kind != OrderKind.PURCHASE:
            return False
        first = await db.scalar(
            select(Order.id)
            .join(LedgerJournal, LedgerJournal.reference_id == Order.id)
            .where(
                Order.shop_id == customer.shop_id,
                Order.customer_id == customer.id,
                Order.kind == OrderKind.PURCHASE,
                LedgerJournal.shop_id == customer.shop_id,
                LedgerJournal.kind == "charge",
                LedgerJournal.reference_type == "order",
            )
            .order_by(LedgerJournal.id)
            .limit(1)
        )
        return first == order.id
    return True


async def award(db: AsyncSession, order: Order, cfg: dict[str, Any]) -> None:
    if order.status != OrderStatus.COMPLETED or order.kind not in {
        OrderKind.PURCHASE,
        OrderKind.RENEW,
        OrderKind.EXTRA_VOLUME,
        OrderKind.EXTRA_DAYS,
    }:
        return
    rate = cfg.get(f"rebate_{order.kind.value}_percent", 0)
    if type(rate) is not int or not 1 <= rate <= 100 or order.amount <= 0:
        return
    amount = order.amount * rate // 100
    if not amount:
        return
    customer = await db.scalar(
        select(Customer)
        .where(Customer.id == order.customer_id, Customer.shop_id == order.shop_id)
        .with_for_update()
    )
    if not customer or not await eligible(db, customer, order, cfg):
        return
    prefix = f"order:{order.id}:"
    key = prefix + "cashback"
    keys = set(
        await db.scalars(
            select(LedgerJournal.idempotency_key).where(
                LedgerJournal.shop_id == order.shop_id,
                LedgerJournal.idempotency_key.in_([prefix + "charge", prefix + "refund", key]),
            )
        )
    )
    if keys != {prefix + "charge"}:
        return
    await wallet.reward(
        db, order.shop_id, customer.id, amount, key=key, memo=f"Cashback · {order.kind.value} #{order.id}"
    )


async def history(db: AsyncSession, customer: Customer, before: int = 0) -> list[tuple[int, int, str]]:
    from paurubot.db.models import LedgerAccount, LedgerEntry

    stmt = (
        select(LedgerEntry.id, LedgerEntry.amount, LedgerJournal.idempotency_key)
        .join(LedgerJournal, LedgerJournal.id == LedgerEntry.journal_id)
        .join(LedgerAccount, LedgerAccount.id == LedgerEntry.account_id)
        .where(
            LedgerAccount.shop_id == customer.shop_id,
            LedgerAccount.customer_id == customer.id,
            LedgerJournal.shop_id == customer.shop_id,
            LedgerJournal.idempotency_key.endswith(":cashback")
            | LedgerJournal.idempotency_key.endswith(":cashback:reverse"),
        )
    )
    if before:
        stmt = stmt.where(LedgerEntry.id < before)
    return [(i, n, k) for i, n, k in await db.execute(stmt.order_by(LedgerEntry.id.desc()).limit(11))]
