"""Referral rewards on a referred customer's first paid order (GRW-01), with limits against
farming fake referrals (GRW-09): a minimum order and a daily cap per referrer."""

from __future__ import annotations

from datetime import timedelta

from sqlalchemy import func, select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core import settings as shop_settings
from paurubot.db.base import utcnow
from paurubot.db.models import Customer, LedgerEntry, LedgerJournal, Order, OrderKind
from paurubot.ledger import wallet
from paurubot.ledger.accounts import wallet_account


async def rewards_today(session: AsyncSession, shop_id: int, referrer_id: int, days: int = 1) -> int:
    account = await wallet_account(session, shop_id, referrer_id)
    from paurubot.db.models import LedgerAccount

    count = await session.scalar(
        select(func.count(LedgerJournal.id))
        .join(LedgerEntry, LedgerEntry.journal_id == LedgerJournal.id)
        .where(
            (LedgerEntry.account_id == account.id)
            | LedgerEntry.account_id.in_(
                select(LedgerAccount.id).where(
                    LedgerAccount.shop_id == shop_id, LedgerAccount.code == f"invites:{referrer_id}"
                )
            ),
            LedgerJournal.idempotency_key.like("referral:%"),
            LedgerJournal.created_at >= utcnow() - timedelta(days=days),
        )
    )
    return int(count or 0)


def invite_counts(customer: Customer, cfg: dict[str, object]) -> bool:
    """Foxima's referral anti-abuse: a verified phone and a minimum account age, when the shop
    asks for them (both off by default)."""
    if cfg.get("referral_require_phone") and not customer.phone:
        return False
    hours = int(cfg.get("referral_min_account_hours") or 0)  # type: ignore[call-overload]
    if hours and customer.created_at and customer.created_at > utcnow() - timedelta(hours=hours):
        return False
    return True


async def reward_referrer(session: AsyncSession, order: Order) -> int:
    """The inviter's share of a referred customer's paid order: the first one, or every one when the
    shop pays commission on all purchases (GRW-09)."""
    if order.kind == OrderKind.TRIAL or order.amount <= 0:
        return 0
    customer = await session.get(Customer, order.customer_id)
    if customer is None or customer.referrer_id is None:
        return 0
    cfg = await shop_settings.load(session, order.shop_id)
    if not cfg["referral_enabled"]:
        return 0
    if not invite_counts(customer, cfg):
        return 0  # not yet: a later purchase still counts once the friend qualifies
    from paurubot.core import referral_rewards

    if cfg.get("inviter_coupon_percent") and order.kind == OrderKind.PURCHASE:
        from paurubot.core.event_coupon import issue
        from paurubot.db.models import OrderStatus

        if (
            order.status == OrderStatus.COMPLETED
            and customer.shop_id == order.shop_id
            and order.amount >= int(cfg.get("referral_min_order") or 0)
        ):
            previous = await session.scalar(
                select(Order.id)
                .where(
                    Order.shop_id == order.shop_id,
                    Order.customer_id == customer.id,
                    Order.id != order.id,
                    Order.kind == OrderKind.PURCHASE,
                    Order.amount > 0,
                    Order.completed_at.is_not(None),
                )
                .limit(1)
            )
            inviter = await session.get(Customer, customer.referrer_id)
            if (
                previous is None
                and inviter
                and inviter.shop_id == order.shop_id
                and inviter.id != customer.id
            ):
                await issue(session, inviter, int(cfg["inviter_coupon_percent"]), f"inviter:{customer.id}")

    # Toward the referrer's reward config, whatever the cash rules say below.
    await referral_rewards.count_purchase(session, order, customer, cfg)
    if not referral_rewards.cash_on(cfg):
        return 0
    repeat = customer.referral_rewarded
    if repeat and not cfg["referral_every_purchase"]:
        return 0
    if order.amount < int(cfg["referral_min_order"] or 0):
        return 0  # a later, larger purchase still counts
    referrer = await session.get(Customer, customer.referrer_id)
    if referrer is None or referrer.is_banned:
        return 0
    daily = int(cfg["referral_daily_max"] or 0)
    if daily and await rewards_today(session, order.shop_id, referrer.id) >= daily:
        return 0
    monthly = int(cfg["referral_monthly_max"] or 0)
    if monthly and await rewards_today(session, order.shop_id, referrer.id, days=30) >= monthly:
        return 0
    percent = int(cfg["referral_percent"] or 0)
    if repeat and cfg["referral_repeat_percent"] is not None:
        percent = int(cfg["referral_repeat_percent"])
    reward = order.amount * percent // 100
    customer.referral_rewarded = True
    key = f"referral:{customer.id}:order:{order.id}" if repeat else f"referral:{customer.id}"
    # What this order did, so voiding its payment can take it back (REF-01).
    order.params = {
        **(order.params or {}),
        "referral": {"key": key if reward > 0 else None, "first": not repeat},
    }
    if reward <= 0:
        return 0
    separate = bool(cfg.get("referral_separate") and not referrer.is_reseller)
    await wallet.reward(
        session,
        order.shop_id,
        customer.referrer_id,
        reward,
        key=key,
        separate=separate,
        memo=f"referral reward for customer {customer.id}",
    )
    from paurubot.ledger.accounts import wallet_balance
    from paurubot.worker import queue

    balance = await wallet_balance(session, order.shop_id, customer.referrer_id)
    await queue.enqueue(
        session,
        "notify",
        "referral_reward",
        {
            "customer_id": customer.referrer_id,
            "amount": reward,
            # For the shop's commission report: who bought, which order, the referrer's balance.
            "separate": separate,
            "buyer_id": customer.id,
            "order_id": order.id,
            "percent": percent,
            "balance_after": balance,
        },
        shop_id=order.shop_id,
        dedupe_key=f"{key}:notify",
    )
    return reward
