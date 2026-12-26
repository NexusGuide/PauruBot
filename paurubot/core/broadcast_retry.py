"""A single retry, restricted to a snapshot of eligible previous recipients."""

from typing import Literal

from sqlalchemy import insert, literal, select
from sqlalchemy.dialects.postgresql import insert as pg_insert
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core import broadcasts
from paurubot.db.models import Broadcast, Customer, JobStatus
from paurubot.db.models.ops import BroadcastRecipient as Recipient


async def failure(session: AsyncSession, row: Broadcast, customer: Customer, reason: str) -> None:
    stmt = pg_insert(Recipient).values(broadcast_id=row.id, customer_id=customer.id, reason=reason)
    await session.execute(
        stmt.on_conflict_do_update(
            index_elements=[Recipient.broadcast_id, Recipient.customer_id], set_={"reason": reason}
        )
    )


async def create_retry(
    session: AsyncSession, row: Broadcast, staff_id: int | None, group: Literal["failed", "unknown", "both"]
) -> Broadcast | None:
    from paurubot.notifications.handlers import _audience

    await session.refresh(row, with_for_update=True)
    if row.status != JobStatus.DONE or row.audience.get("retry_id") or row.audience.get("retry_of"):
        return None
    reasons = ["failed", "blocked", "deleted"] if group != "unknown" else []
    if group != "failed":
        reasons.append("unknown")
    targets = (
        select(Customer.id)
        .join(Recipient, Recipient.customer_id == Customer.id)
        .where(Recipient.broadcast_id == row.id, Recipient.reason.in_(reasons), *_audience(row))
    )
    if await session.scalar(targets.limit(1)) is None:
        return None
    retry = Broadcast(
        shop_id=row.shop_id,
        created_by_staff_id=staff_id,
        source_chat_id=row.source_chat_id,
        source_message_id=row.source_message_id,
        text=row.text,
        buttons=row.buttons,
        audience={**row.audience, "retry_of": row.id, "retry_group": group},
    )
    session.add(retry)
    await session.flush()
    await session.execute(
        insert(Recipient).from_select(
            ["broadcast_id", "customer_id", "reason"],
            targets.with_only_columns(literal(retry.id), Customer.id, literal("target")),
        )
    )
    row.audience = {**row.audience, "retry_id": retry.id}
    await broadcasts.start(session, retry)
    return retry
