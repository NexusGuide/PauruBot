"""Non-spendable referral balances. The normal wallet keeps its unique customer FK."""

from sqlalchemy import Select, select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.models import (
    Customer,
    LedgerAccount,
    LedgerAccountKind,
    LedgerEntry,
    LedgerJournal,
    VerifiedCard,
)
from paurubot.ledger.accounts import _ensure
from paurubot.ledger.posting import LedgerError, transfer


async def income(session: AsyncSession, shop_id: int, customer_id: int) -> LedgerAccount:
    return await _ensure(session, shop_id, f"invites:{customer_id}", LedgerAccountKind.REFERRAL)


async def minimum(session: AsyncSession, shop_id: int) -> int:
    from paurubot.core import settings

    return max(1, int((await settings.load(session, shop_id)).get("referral_min_payout") or 0))


async def request_card(session: AsyncSession, c: Customer, amount: int, card_id: int, message_id: int) -> int:
    if c.is_banned or not await minimum(session, c.shop_id) <= amount < 2**63 or not 0 < card_id < 2**63:
        raise LedgerError("invalid withdrawal")
    card = await session.scalar(
        select(VerifiedCard)
        .where(
            VerifiedCard.id == card_id,
            VerifiedCard.customer_id == c.id,
            VerifiedCard.shop_id == c.shop_id,
            VerifiedCard.status == "approved",
        )
        .with_for_update()
    )
    if not card:
        raise LedgerError("unapproved card")
    src = await income(session, c.shop_id, c.id)
    hold = await _ensure(session, c.shop_id, f"payout:{c.id}:{message_id}", LedgerAccountKind.REFERRAL)
    result = await transfer(
        session,
        shop_id=c.shop_id,
        source_id=src.id,
        target_id=hold.id,
        amount=amount,
        kind="invite_request",
        reference_type="verified_card",
        reference_id=card.id,
        idempotency_key=f"invite-request:{c.id}:{message_id}",
        memo=card.masked,
    )
    return result.journal.id


async def convert(session: AsyncSession, c: Customer, amount: int, message_id: int) -> None:
    from paurubot.ledger.accounts import wallet_account

    if c.is_banned or not 0 < amount < 2**63:
        raise LedgerError("invalid amount")
    src = await income(session, c.shop_id, c.id)
    dest = await wallet_account(session, c.shop_id, c.id)
    await transfer(
        session,
        shop_id=c.shop_id,
        source_id=src.id,
        target_id=dest.id,
        amount=amount,
        kind="invite_convert",
        idempotency_key=f"invite-convert:{c.id}:{message_id}",
    )


async def summary(session: AsyncSession, c: Customer) -> tuple[int, int, int]:
    from sqlalchemy import func

    from paurubot.db.models import LedgerEntry, LedgerJournal

    available = await session.scalar(
        select(LedgerAccount.balance).where(
            LedgerAccount.shop_id == c.shop_id, LedgerAccount.code == f"invites:{c.id}"
        )
    )
    holds = select(LedgerAccount.id).where(
        LedgerAccount.shop_id == c.shop_id, LedgerAccount.code.like(f"payout:{c.id}:%")
    )
    pending = await session.scalar(select(func.sum(LedgerAccount.balance)).where(LedgerAccount.id.in_(holds)))
    paid = await session.scalar(
        select(func.sum(LedgerEntry.amount))
        .join(LedgerJournal, LedgerJournal.id == LedgerEntry.journal_id)
        .where(LedgerEntry.account_id.in_(holds), LedgerJournal.kind == "invite_paid")
    )
    return int(available or 0), int(pending or 0), -int(paid or 0)


def pending_query(shop_id: int) -> Select[tuple[LedgerJournal, LedgerAccount]]:
    return (
        select(LedgerJournal, LedgerAccount)
        .join(LedgerEntry, LedgerEntry.journal_id == LedgerJournal.id)
        .join(LedgerAccount, LedgerAccount.id == LedgerEntry.account_id)
        .where(
            LedgerJournal.shop_id == shop_id,
            LedgerJournal.kind == "invite_request",
            LedgerAccount.shop_id == shop_id,
            LedgerEntry.amount > 0,
            LedgerAccount.balance > 0,
            LedgerAccount.code.like("payout:%"),
        )
        .order_by(LedgerJournal.id)
    )


async def settle(session: AsyncSession, shop_id: int, jid: int, actor: int, paid: bool) -> None:
    from paurubot.ledger.accounts import system_account

    if not 0 < jid < 2**63:
        raise LedgerError("invalid id")
    row = (
        await session.execute(
            pending_query(shop_id)
            .where(LedgerJournal.id == jid)
            .with_for_update(of=LedgerJournal)
            .execution_options(populate_existing=True)
        )
    ).one_or_none()
    if not row:
        raise LedgerError("request not pending")
    request, hold = row
    uid = int(hold.code.split(":")[1])
    if paid:
        card = await session.get(VerifiedCard, request.reference_id)
        if not card or card.shop_id != shop_id or card.customer_id != uid or card.status != "approved":
            raise LedgerError("card no longer approved")
        dest = await system_account(session, shop_id, "bank")
    else:
        dest = await income(session, shop_id, uid)
    await transfer(
        session,
        shop_id=shop_id,
        source_id=hold.id,
        target_id=dest.id,
        amount=int(hold.balance),
        kind="invite_paid" if paid else "invite_return",
        reference_type="invite_request",
        reference_id=jid,
        actor=f"telegram:{actor}",
        idempotency_key=f"invite-settle:{jid}",
    )
