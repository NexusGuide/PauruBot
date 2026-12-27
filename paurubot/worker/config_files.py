"""Deliver a fresh subscription file separately from the order notification."""

from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.core import settings
from paurubot.db.models import Customer, Order, OrderKind, OrderStatus, Panel, Plan, Service, ServiceStatus
from paurubot.worker import queue
from paurubot.worker.runner import Defer, Permanent, Retry

QUEUE = "config_files"
KIND = "deliver_config_file"


async def schedule(session: AsyncSession, order: Order) -> None:
    if order.kind not in {OrderKind.PURCHASE, OrderKind.TRIAL} or order.params.get("batch"):
        return
    if (await settings.load(session, order.shop_id)).get("auto_file_delivery_enabled"):
        await queue.enqueue(
            session,
            QUEUE,
            KIND,
            {"order_id": order.id},
            shop_id=order.shop_id,
            dedupe_key=f"order:{order.id}:config_file",
            max_attempts=10,
        )


async def deliver(session: AsyncSession, job: queue.Claimed) -> None:
    from aiogram.types import BufferedInputFile

    from paurubot.foxima.services_ext import render_delivery_file
    from paurubot.notifications import telegram
    from paurubot.panels.registry import delivery_of
    from paurubot.provisioning import lifecycle

    order = await session.get(Order, int(job.payload["order_id"]))
    if (
        not order
        or order.shop_id != job.shop_id
        or order.status != OrderStatus.COMPLETED
        or not order.service_id
    ):
        return
    service = await session.get(Service, order.service_id)
    customer = await session.get(Customer, order.customer_id)
    if (
        not service
        or not customer
        or service.shop_id != order.shop_id
        or customer.shop_id != order.shop_id
        or service.customer_id != customer.id
        or customer.is_banned
        or customer.blocked_bot_at
        or telegram.is_guest_chat(customer.telegram_id)
        or service.status not in {ServiceStatus.ACTIVE, ServiceStatus.ON_HOLD}
    ):
        return
    cfg = await settings.load(session, order.shop_id)
    if not cfg.get("auto_file_delivery_enabled"):
        return
    panel = await session.get(Panel, service.panel_id)
    if (
        not panel
        or panel.shop_id != order.shop_id
        or panel.national_mode
        or delivery_of(panel.kind) != "subscription"
    ):
        return
    if not service.subscription_url:
        raise Retry("subscription not ready")
    try:
        links = await lifecycle.links(session, service)
    except Exception as exc:
        raise Retry("config lookup failed") from exc
    if not links:
        raise Retry("configs not ready")
    plan = await session.get(Plan, order.plan_id) if order.plan_id else None
    rendered = await render_delivery_file(
        session,
        shop_id=order.shop_id,
        target_key="config",
        username=service.panel_username,
        panel_id=panel.id,
        panel_name=panel.name,
        plan_title=plan.title if plan else "",
        payload_text="\n".join(links),
    )
    bot = await telegram.bot_for(order.shop_id)
    if not bot:
        raise Retry("shop bot unavailable")
    document = BufferedInputFile(rendered.content, rendered.filename)
    try:
        await telegram.deliver(
            lambda: bot.send_document(
                customer.telegram_id, document, caption=rendered.caption or None, parse_mode=None
            )
        )
    except telegram.Undeliverable as exc:
        raise Permanent("config recipient unavailable") from exc
    except Retry as exc:
        if exc.retry_after is not None:
            raise Defer("Telegram flood control", seconds=exc.retry_after) from exc
        raise
