"""Optional first-entry review, independent of bans and purchase verification."""

import secrets

from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.base import utcnow
from paurubot.db.models import Customer


def gate(c: Customer, created: bool, enabled: bool) -> str | None:
    if not enabled:
        return None
    if created and not c.admission:
        c.admission = {
            "status": "pending",
            "token": secrets.token_hex(5),
            "submitted": int(utcnow().timestamp()),
        }
    state = (c.admission or {}).get("status")
    if state == "declined":
        return "admission_declined"
    return "admission_pending" if state == "pending" else None


async def waiting(db: AsyncSession, shop_id: int, after: int = 0) -> list[Customer]:
    return list(
        await db.scalars(
            select(Customer)
            .where(
                Customer.shop_id == shop_id,
                Customer.id > after,
                Customer.is_banned.is_(False),
                Customer.admission["status"].as_string() == "pending",
            )
            .order_by(Customer.id)
            .limit(11)
        )
    )


async def decide(
    db: AsyncSession, shop_id: int, cid: int, token: str, actor: int, *, reason: str = ""
) -> bool:
    c = await db.scalar(
        select(Customer)
        .where(Customer.id == cid, Customer.shop_id == shop_id)
        .with_for_update()
        .execution_options(populate_existing=True)
    )
    if not c or c.is_banned:
        return False
    data = c.admission or {}
    if data.get("status") != "pending" or data.get("token") != token:
        return False
    c.admission = {
        **data,
        "status": "declined" if reason else "approved",
        "reason": reason,
        "actor": actor,
        "decided": int(utcnow().timestamp()),
    }
    await db.flush()
    return True


async def reopen(db: AsyncSession, shop_id: int, cid: int) -> bool:
    c = await db.scalar(
        select(Customer)
        .where(Customer.id == cid, Customer.shop_id == shop_id)
        .with_for_update()
        .execution_options(populate_existing=True)
    )
    if not c or c.is_banned or (c.admission or {}).get("status") != "declined":
        return False
    c.admission = None
    gate(c, True, True)
    await db.flush()
    return True


async def counts(db: AsyncSession, shop_id: int) -> dict[str, int]:
    from sqlalchemy import func

    status = Customer.admission["status"].as_string().label("review_state")
    rows = await db.execute(
        select(status, func.count(Customer.id))
        .where(Customer.shop_id == shop_id, Customer.is_banned.is_(False), Customer.admission.is_not(None))
        .group_by("review_state")
    )
    return {state: count for state, count in rows}
