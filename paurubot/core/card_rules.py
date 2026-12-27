"""Per-customer card access rules (Foxima parity): a block list and an optional allow list.

The rules are checked before a card payment is created, so a blocked customer never sees a receipt
step that would only be refused later.
"""

from __future__ import annotations

from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.models.foxima import CardAccessRule


async def deny_reason(session: AsyncSession, shop_id: int, customer_id: int) -> str | None:
    """The locale key refusing card payments for this customer, or None when allowed."""
    rows = list(await session.scalars(select(CardAccessRule).where(CardAccessRule.shop_id == shop_id)))
    if not rows:
        return None
    if any(row.rule_kind == "block" and row.customer_id == customer_id for row in rows):
        return "card_blocked"
    allow = [row for row in rows if row.rule_kind == "whitelist"]
    if allow and not any(row.customer_id == customer_id for row in allow):
        return "card_not_allowed"
    return None
