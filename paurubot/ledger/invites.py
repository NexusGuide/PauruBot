"""Non-spendable referral balances. The normal wallet keeps its unique customer FK."""

from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.models import LedgerAccount, LedgerAccountKind
from paurubot.ledger.accounts import _ensure


async def income(session: AsyncSession, shop_id: int, customer_id: int) -> LedgerAccount:
    return await _ensure(session, shop_id, f"invites:{customer_id}", LedgerAccountKind.REFERRAL)
