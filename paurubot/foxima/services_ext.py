"""Service extensions: Date/Multi Reserved Renewals, Auto Config Files, National Shelves, Test Policy, Notes & Disputes."""

from __future__ import annotations

import re
from dataclasses import dataclass
from datetime import datetime
from typing import Any

from sqlalchemy import func, select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.base import utcnow
from paurubot.db.models.foxima import (
    ConfigFileRule,
    NationalShelf,
    NationalShelfItem,
    NationalShelfMap,
    ServiceCustomerNote,
    ServiceDispute,
    TestAccountUserOverride,
)

SAFE_FILENAME_RE = re.compile(r"[^A-Za-z0-9._-]+")
RESERVATION_TRIGGERS = ("either", "traffic", "expire", "date", "immediate", "multi")


def evaluate_reservation_trigger(
    trigger: str,
    *,
    now: datetime,
    used_bytes: int,
    data_limit: int,
    expire_at: datetime | None,
    scheduled_date: datetime | None = None,
    conditions: list[str] | None = None,
) -> tuple[bool, str]:
    """Evaluate reserved renewal triggers including exact scheduled date & multi-condition rules."""
    trig = (trigger or "either").strip().lower()
    if trig == "immediate":
        return True, "immediate"

    traffic_done = data_limit > 0 and used_bytes >= data_limit
    expire_done = expire_at is not None and now >= expire_at
    date_done = scheduled_date is not None and now >= scheduled_date

    if trig == "traffic":
        return (True, "traffic") if traffic_done else (False, "waiting_traffic")
    if trig == "expire":
        return (True, "expire") if expire_done else (False, "waiting_expire")
    if trig == "date":
        return (True, "date") if date_done else (False, "waiting_date")
    if trig == "multi":
        selected = [c.strip().lower() for c in (conditions or []) if c.strip()]
        if not selected:
            selected = ["traffic", "expire", "date"]
        checks = {"traffic": traffic_done, "expire": expire_done, "date": date_done}
        for cond in selected:
            if checks.get(cond):
                return True, cond
        return False, "waiting_multi"
    if traffic_done:
        return True, "traffic"
    if expire_done:
        return True, "expire"
    if date_done:
        return True, "date"
    return False, "waiting"


@dataclass(slots=True, frozen=True)
class RenderedConfigFile:
    filename: str
    caption: str
    content: bytes


def render_config_file(
    *,
    username: str,
    panel_name: str,
    payload_text: str,
    rule: ConfigFileRule | None = None,
    plan_title: str = "",
) -> RenderedConfigFile:
    """Render filename, extension, caption and UTF-8 bytes for automatic config file delivery."""
    ctx = {
        "username": username or "config",
        "panel": panel_name or "vpn",
        "plan": plan_title or "",
    }
    tpl_name = rule.filename_template if rule and rule.filename_template else "{username}"
    ext = (rule.extension if rule and rule.extension else "txt").lstrip(".").lower()[:12] or "txt"
    caption_tpl = rule.caption_template if rule else ""
    try:
        raw_name = tpl_name.format(**ctx)
    except Exception:
        raw_name = username or "config"
    safe_stem = SAFE_FILENAME_RE.sub("_", raw_name).strip("._") or "config"
    try:
        caption = caption_tpl.format(**ctx) if caption_tpl else ""
    except Exception:
        caption = caption_tpl
    return RenderedConfigFile(
        filename=f"{safe_stem}.{ext}",
        caption=caption,
        content=(payload_text or "").encode("utf-8"),
    )


async def resolve_file_rule(
    session: AsyncSession, shop_id: int, panel_id: int | None, target_key: str = "*"
) -> ConfigFileRule | None:
    """Find the most specific active ConfigFileRule (exact key -> panel wildcard -> shop wildcard)."""
    stmt = (
        select(ConfigFileRule)
        .where(ConfigFileRule.shop_id == shop_id, ConfigFileRule.is_active.is_(True))
        .order_by(ConfigFileRule.id.desc())
    )
    rules = list((await session.execute(stmt)).scalars().all())
    for candidate in (
        (panel_id, target_key),
        (panel_id, "*"),
        (None, target_key),
        (None, "*"),
    ):
        for rule in rules:
            if rule.panel_id == candidate[0] and rule.target_key == candidate[1]:
                return rule
    return None


async def render_delivery_file(
    session: AsyncSession,
    *,
    shop_id: int,
    target_key: str,
    username: str,
    payload_text: str,
    panel_id: int | None = None,
    panel_name: str = "",
    plan_title: str = "",
    default_extension: str = "txt",
) -> RenderedConfigFile:
    """Render a delivered file with the shop's naming/caption rule (defaults when none matches)."""
    rule = await resolve_file_rule(session, shop_id, panel_id, target_key)
    rendered = render_config_file(
        username=username,
        panel_name=panel_name,
        payload_text=payload_text,
        rule=rule,
        plan_title=plan_title,
    )
    if rule is None and default_extension != "txt":
        stem = rendered.filename.rsplit(".", 1)[0]
        return RenderedConfigFile(
            filename=f"{stem}.{default_extension.lstrip('.').lower()[:12]}",
            caption=rendered.caption,
            content=rendered.content,
        )
    return rendered


async def dispense_from_national_shelf(
    session: AsyncSession,
    shop_id: int,
    *,
    source_panel_id: int | None,
    category_id: int | None,
    customer_id: int,
) -> NationalShelfItem | None:
    """Atomically claim one available backup config from the mapped national-network shelf."""
    map_stmt = select(NationalShelfMap).where(NationalShelfMap.shop_id == shop_id)
    if source_panel_id is not None:
        map_stmt = map_stmt.where(NationalShelfMap.source_panel_id == source_panel_id)
    mappings = list((await session.execute(map_stmt)).scalars().all())
    shelf_ids: list[int] = []
    for m in mappings:
        if category_id is not None and m.category_id == category_id:
            shelf_ids.insert(0, m.shelf_id)
        elif m.category_id is None:
            shelf_ids.append(m.shelf_id)
    if not shelf_ids:
        active_shelves = (
            (
                await session.execute(
                    select(NationalShelf.id).where(
                        NationalShelf.shop_id == shop_id, NationalShelf.is_active.is_(True)
                    )
                )
            )
            .scalars()
            .all()
        )
        shelf_ids = list(active_shelves)
    if not shelf_ids:
        return None
    item = (
        await session.execute(
            select(NationalShelfItem)
            .where(
                NationalShelfItem.shop_id == shop_id,
                NationalShelfItem.shelf_id.in_(shelf_ids),
                NationalShelfItem.status == "available",
            )
            .order_by(NationalShelfItem.id.asc())
            .with_for_update(skip_locked=True)
            .limit(1)
        )
    ).scalar_one_or_none()
    if item is None:
        return None
    item.status = "delivered"
    item.assigned_customer_id = customer_id
    item.delivered_at = utcnow()
    await session.flush()
    return item


async def check_test_eligibility(
    session: AsyncSession,
    shop_id: int,
    *,
    customer_id: int,
    panel_id: int,
    used_count_on_panel: int,
    panel_test_policies: dict[str, Any] | None,
    default_limit: int = 1,
) -> tuple[bool, str, dict[str, Any]]:
    """Evaluate per-panel test policy AND per-user test override (with on_hold_test support)."""
    policy = (panel_test_policies or {}).get(str(panel_id)) or {}
    if policy.get("enabled") is False:
        return False, "panel_test_disabled", policy
    override = (
        (
            await session.execute(
                select(TestAccountUserOverride).where(
                    TestAccountUserOverride.shop_id == shop_id,
                    TestAccountUserOverride.customer_id == customer_id,
                    TestAccountUserOverride.panel_id.in_([panel_id, None]),
                )
            )
        )
        .scalars()
        .first()
    )
    if override is not None:
        if override.blocked:
            return False, "user_test_blocked", policy
        limit = max(0, int(override.max_trials))
    else:
        limit = max(0, int(policy.get("max_per_user", default_limit)))
    if limit > 0 and used_count_on_panel >= limit:
        return False, "test_limit_reached", policy
    return True, "ok", policy


async def set_customer_service_note(
    session: AsyncSession,
    *,
    shop_id: int,
    service_id: int,
    customer_id: int,
    note_text: str,
) -> ServiceCustomerNote:
    cleaned = (note_text or "").strip()[:500]
    row = (
        await session.execute(select(ServiceCustomerNote).where(ServiceCustomerNote.service_id == service_id))
    ).scalar_one_or_none()
    if row is None:
        row = ServiceCustomerNote(
            shop_id=shop_id,
            service_id=service_id,
            customer_id=customer_id,
            note=cleaned,
            previous_note="",
        )
        session.add(row)
    else:
        row.previous_note = row.note
        row.note = cleaned
    await session.flush()
    return row


async def create_service_dispute(
    session: AsyncSession,
    *,
    shop_id: int,
    service_id: int,
    customer_id: int,
    category: str,
    message: str,
    province: str | None = None,
    operators: list[str] | None = None,
) -> ServiceDispute:
    row = ServiceDispute(
        province=province,
        operators=list(dict.fromkeys(operators or [])),
        shop_id=shop_id,
        service_id=service_id,
        customer_id=customer_id,
        category=(category or "connection").strip()[:48],
        message=(message or "").strip()[:2000],
        status="open",
    )
    session.add(row)
    await session.flush()
    return row


async def resolve_service_dispute(
    session: AsyncSession,
    *,
    dispute: ServiceDispute,
    staff_id: int,
    reply: str,
    status: str = "resolved",
) -> ServiceDispute:
    dispute.status = status if status in {"resolved", "rejected", "open"} else "resolved"
    dispute.staff_reply = (reply or "").strip()[:2000]
    dispute.resolved_by_staff_id = staff_id
    dispute.resolved_at = utcnow()
    await session.flush()
    return dispute


async def shelf_counts(session: AsyncSession, shop_id: int) -> dict[int, dict[str, int]]:
    rows = (
        await session.execute(
            select(
                NationalShelfItem.shelf_id,
                NationalShelfItem.status,
                func.count(NationalShelfItem.id),
            )
            .where(NationalShelfItem.shop_id == shop_id)
            .group_by(NationalShelfItem.shelf_id, NationalShelfItem.status)
        )
    ).all()
    out: dict[int, dict[str, int]] = {}
    for shelf_id, st, cnt in rows:
        bucket = out.setdefault(int(shelf_id), {"available": 0, "delivered": 0})
        bucket[str(st)] = int(cnt)
    return out
