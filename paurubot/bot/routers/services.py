from __future__ import annotations

import logging
from typing import Any

from aiogram import F, Router
from aiogram.filters import Command
from aiogram.fsm.context import FSMContext
from aiogram.types import BufferedInputFile, CallbackQuery, Message
from aiogram.utils.keyboard import InlineKeyboardBuilder
from sqlalchemy import func, select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot import kv
from paurubot.bot import infocard, keyboards
from paurubot.bot.callbacks import Svc
from paurubot.bot.keyboards import STATUS_ICON
from paurubot.bot.routers.start import menu
from paurubot.bot.states import ServiceStates
from paurubot.bot.utils import Btn, error_text, show
from paurubot.bot.views import qr_png, service_card
from paurubot.core import auto_renew
from paurubot.core import settings as shop_settings
from paurubot.core.formatting import esc
from paurubot.core.orders import MOVABLE, OrderError, can_change, service_extras
from paurubot.db.models import Customer, Plan, Service, ServiceStatus
from paurubot.i18n import Texts
from paurubot.panels import PanelError
from paurubot.panels.registry import delivery_of
from paurubot.provisioning import lifecycle
from paurubot.provisioning.subscription import customer_link

log = logging.getLogger(__name__)
router = Router(name="services")


@router.message(Command("volumenow"), F.chat.type == "private")
async def volume_now(message: Message, session: AsyncSession, customer: Customer, t: Texts) -> None:
    from paurubot.core.orders import release_volume

    args = (message.text or "").split()
    if len(args) != 3 or not args[1].isdecimal() or len(args[1]) > 18 or args[2] != "confirm":
        await message.answer("/volumenow 123 confirm")
        return
    s = await owned(session, customer, int(args[1]))
    if s and s.shop_id == customer.shop_id and await release_volume(session, s.id):
        await session.commit()
        await message.answer(t("order_processing"))
    else:
        await message.answer(t("no_volume_wait"))


async def owned(session: AsyncSession, customer: Customer, service_id: int) -> Service | None:
    service = await session.get(Service, service_id)
    if service is None or service.customer_id != customer.id or service.status == ServiceStatus.DELETED:
        return None
    return service


def _renewable(service: Service) -> bool:
    return can_change(service, "renew") and (
        service.panel is None or (service.panel.options or {}).get("allow_renewals") is not False
    )


def _auto_offer(service: Service, cfg: dict[str, Any]) -> bool | None:
    """Whether auto-renewal is on, or None where the service has nothing it could buy (F-02)."""
    if service.is_trial:
        return None
    if not _renewable(service) and service_extras(cfg, service) == (None, None):
        return None if auto_renew.rule(service) is None else False
    return auto_renew.is_on(service)


def _service_markup(t: Texts, service: Service, cfg: dict[str, Any]):  # type: ignore[no-untyped-def]
    return keyboards.service_kb(
        t,
        service,
        extras=service_extras(cfg, service),
        upgrade=bool(cfg["upgrade_enabled"]),
        move=bool(cfg["move_enabled"])
        and service.status in MOVABLE
        and not (service.panel and service.panel.national_mode),
        card=bool(cfg["info_card_enabled"]),
        cancel=bool(cfg["self_delete_enabled"]) and not (service.panel and service.panel.national_mode),
        link=customer_link(service, cfg),
        auto=_auto_offer(service, cfg),
    )


async def list_services(
    event: Message | CallbackQuery, session: AsyncSession, customer: Customer, t: Texts, page: int = 0
) -> None:
    from paurubot.bot.service_layout import layout, page_shape
    from paurubot.core import stock

    base = select(Service).where(Service.customer_id == customer.id, Service.status != ServiceStatus.DELETED)
    total = int(await session.scalar(select(func.count()).select_from(base.subquery())) or 0)
    has_stock = bool(await stock.for_customer(session, customer.id, limit=1))
    shop_cfg = await shop_settings.load(session, customer.shop_id)
    claim = bool(shop_cfg.get("service_import_enabled"))
    if claim:
        claim = not bool(await kv.get_redis().exists(_hidden_key(customer)))
    first = bool(shop_cfg.get("service_import_first"))
    guides = bool(shop_cfg.get("connection_guides"))
    if not total and not has_stock:
        await show(
            event,
            t("no_services"),
            keyboards.services_kb(t, [], 0, False, claim=claim, guides=guides, claim_first=first),
        )
        return
    prefs = await layout(customer)
    # Reserve room for navigation and actions within Telegram's 100-button limit.
    row_count, width = page_shape(prefs)
    prefs = {**prefs, "columns": width}
    limit = width * row_count
    page = min(max(0, page), max(0, total - 1) // limit)
    rows = list(await session.scalars(base.order_by(Service.id.desc()).offset(page * limit).limit(limit)))
    await show(
        event,
        t("services_header", count=total),
        keyboards.services_kb(
            t,
            rows,
            page,
            (page + 1) * limit < total,
            prefs=prefs,
            stock=has_stock,
            muted=customer.alerts_muted,
            all_links=total > 1,
            claim=claim,
            claim_first=first,
            guides=guides,
        ),
    )


@router.callback_query(Svc.filter(F.action == "guides"))
async def guides(call: CallbackQuery, t: Texts, cfg: dict[str, Any]) -> None:
    """Connection guides per device (ClockBot parity): pick one."""
    await call.answer()
    items = cfg.get("connection_guides") or []
    if not items or not isinstance(call.message, Message):
        return
    await call.message.answer(t("guides_choose"), reply_markup=keyboards.guides_kb(t, items))


@router.callback_query(Svc.filter(F.action == "guide"))
async def guide(call: CallbackQuery, callback_data: Svc, t: Texts, cfg: dict[str, Any]) -> None:
    from aiogram.types import InlineKeyboardButton, InlineKeyboardMarkup

    await call.answer()
    items = cfg.get("connection_guides") or []
    if not 0 <= callback_data.id < len(items) or not isinstance(call.message, Message):
        return
    item = items[callback_data.id]
    text = f"<b>{esc(str(item.get('title') or ''))}</b>\n\n{esc(str(item.get('text') or ''))}"
    markup = None
    if item.get("link"):
        markup = InlineKeyboardMarkup(
            inline_keyboard=[[InlineKeyboardButton(text=t("guide_open_link"), url=str(item["link"]))]]
        )
    media, kind = str(item.get("media_url") or ""), str(item.get("media_type") or "photo")
    if media:
        from paurubot.bot.rich_guide import guide_content
        from paurubot.bot.rich_ui import render

        payload = guide_content(
            str(item.get("title") or ""), str(item.get("text") or ""), media, kind, t.locale == "fa"
        )
        if await render(call.message, False, text, markup, {"payload": payload}):
            return
    if media and len(text) <= 1024:
        if kind == "document":
            await call.message.answer_document(media, caption=text, reply_markup=markup)
        elif kind == "audio":
            await call.message.answer_audio(media, caption=text, reply_markup=markup)
        elif kind == "animation":
            await call.message.answer_animation(media, caption=text, reply_markup=markup)
        elif kind == "video":
            await call.message.answer_video(media, caption=text, reply_markup=markup)
        else:
            await call.message.answer_photo(media, caption=text, reply_markup=markup)
        return
    await call.message.answer(text, reply_markup=markup)


@router.callback_query(Svc.filter(F.action == "lookup"))
async def lookup_ask(call: CallbackQuery, t: Texts, state: FSMContext) -> None:
    """Look a subscription up by its link: status, usage and expiry (ClockBot parity)."""
    await call.answer()
    await state.set_state(ServiceStates.lookup)
    if isinstance(call.message, Message):
        await call.message.answer(t("lookup_ask"), reply_markup=keyboards.cancel(t))


@router.message(ServiceStates.lookup, F.text)
async def lookup_text(
    message: Message, session: AsyncSession, customer: Customer, t: Texts, state: FSMContext
) -> None:
    from paurubot.core import sub_links

    service = await sub_links.find(session, customer.shop_id, message.text)
    if service is None or service.status == ServiceStatus.DELETED:
        await message.answer(t("lookup_not_found"))
        return
    await state.clear()
    try:
        await lifecycle.refresh(session, service)
    except PanelError as exc:  # the last known figures, as on the service page
        log.info("lookup refresh failed for service %s: %s", service.id, exc)
    await session.commit()
    await message.answer(service_card(t, service))


def _hidden_key(customer: Customer) -> str:
    return f"hide_import:{customer.shop_id}:{customer.id}:{customer.telegram_id}"


@router.callback_query(Svc.filter(F.action == "hide_import"))
async def hide_import(call: CallbackQuery, customer: Customer, t: Texts, state: FSMContext) -> None:
    await kv.get_redis().set(_hidden_key(customer), "1")
    await state.clear()
    await call.answer()
    await show(call, t("import_hidden"), keyboards.back_to_services(t))


@router.message(Command("show_import"), F.chat.type == "private")
async def restore_import(
    message: Message, customer: Customer, t: Texts, state: FSMContext, session: AsyncSession
) -> None:
    await kv.get_redis().delete(_hidden_key(customer))
    await state.clear()
    await list_services(message, session, customer, t)


@router.callback_query(Svc.filter(F.action == "claim"))
async def claim_ask(call: CallbackQuery, t: Texts, state: FSMContext) -> None:
    """Add a previous service: ask for its subscription link or username."""
    await call.answer()
    await state.set_state(ServiceStates.claim)
    if isinstance(call.message, Message):
        kb = InlineKeyboardBuilder()
        kb.button(text=t("import_hide"), callback_data=Svc(action="hide_import"))
        from paurubot.bot.callbacks import Nav

        kb.button(text=t("btn_cancel"), callback_data=Nav(to="home"))
        await call.message.answer(t("import_ask"), reply_markup=kb.as_markup())


@router.message(ServiceStates.claim, F.text)
async def claim_text(
    message: Message, session: AsyncSession, customer: Customer, t: Texts, state: FSMContext
) -> None:
    from paurubot.core import service_claims

    try:
        result = await service_claims.claim(session, customer, message.text or "")
    except service_claims.ClaimError as exc:
        await session.rollback()
        await message.answer(t(exc.key))
        if exc.key not in {"import_not_found"}:
            await state.clear()
        return
    await state.clear()
    if result.service is None:
        from paurubot.worker import queue

        await queue.enqueue(
            session, "notify", "service_claim", {"claim_id": result.claim.id}, shop_id=customer.shop_id
        )
    await session.commit()
    if result.service is not None:
        await message.answer(t("import_added", name=result.service.panel_username))
    else:
        await message.answer(t("import_waiting"))


@router.callback_query(Svc.filter(F.action == "stock"))
async def stock_list(
    call: CallbackQuery, callback_data: Svc, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    """Ready-made configs this customer bought (CAT-05)."""
    from paurubot.core import stock

    page = max(0, min(callback_data.page, 100000))
    items = await stock.for_customer(session, customer.id, limit=11, offset=page * 10)
    await call.answer()
    if not items:
        await show(call, t("no_services"))
        return
    from aiogram.types import InlineKeyboardButton, InlineKeyboardMarkup

    buttons = [
        [
            InlineKeyboardButton(
                text=item.name or f"#{item.id}", callback_data=Svc(action="stock_send", id=item.id).pack()
            )
        ]
        for item in items[:10]
    ]
    navigation = []
    if page:
        navigation.append(
            InlineKeyboardButton(text="‹", callback_data=Svc(action="stock", page=page - 1).pack())
        )
    if len(items) > 10:
        navigation.append(
            InlineKeyboardButton(text="›", callback_data=Svc(action="stock", page=page + 1).pack())
        )
    if navigation:
        buttons.append(navigation)
    buttons.append([InlineKeyboardButton(text=t("btn_back"), callback_data=Svc(action="list").pack())])
    await show(call, t("stock_header"), InlineKeyboardMarkup(inline_keyboard=buttons))


@router.callback_query(Svc.filter(F.action == "stock_send"))
async def stock_send(
    call: CallbackQuery, callback_data: Svc, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    from paurubot.core import stock
    from paurubot.db.models import StockItem
    from paurubot.notifications import manual_delivery, telegram

    item = await session.get(StockItem, callback_data.id)
    if item is None or item.customer_id != customer.id or item.status != stock.SOLD:
        await call.answer(t("service_not_found"), show_alert=True)
        return
    await call.answer()
    try:
        await manual_delivery.send(customer, item, t("stock_ready"))
    except telegram.Undeliverable:
        pass


@router.message(Btn("btn_services"))
async def services_entry(
    message: Message, session: AsyncSession, customer: Customer, t: Texts, state: FSMContext
) -> None:
    await state.clear()
    from paurubot.bot.routers.foxima import send_section_banner

    await send_section_banner(message, session, shop_id=customer.shop_id, section_id="services")
    await list_services(message, session, customer, t)


@router.callback_query(Svc.filter(F.action == "list"))
async def services_page(
    call: CallbackQuery, callback_data: Svc, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    await call.answer()
    await list_services(call, session, customer, t, max(0, callback_data.page))


@router.callback_query(Svc.filter(F.action == "view"))
async def view(
    call: CallbackQuery,
    callback_data: Svc,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
) -> None:
    service = await owned(session, customer, callback_data.id)
    if service is None:
        await call.answer(t("service_not_found"), show_alert=True)
        return
    try:
        await lifecycle.refresh(session, service)
    except PanelError as exc:
        log.info("refresh failed for service %s: %s", service.id, exc)
    await session.commit()
    await call.answer()
    if service.status == ServiceStatus.DELETED:
        await show(call, t("service_removed_from_panel"))
        return
    await show(
        call,
        service_card(t, service, customer_link(service, cfg), rich=bool(cfg.get("rich_tables_enabled"))),
        await _resale_service_markup(session, t, service, cfg),
    )


@router.callback_query(Svc.filter(F.action == "volume_alert"), F.message.chat.type == "private")
async def volume_alert(
    call: CallbackQuery,
    callback_data: Svc,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
) -> None:
    from paurubot.core.customer_preferences import set_volume_alert

    service = await set_volume_alert(session, customer, callback_data.id, bool(callback_data.value))
    if service is None:
        await call.answer(t("service_not_found"), show_alert=True)
        return
    await session.commit()
    await call.answer(t("alerts_muted") if customer.alerts_muted and not service.volume_muted else None)
    await show(
        call,
        service_card(t, service, customer_link(service, cfg), rich=bool(cfg.get("rich_tables_enabled"))),
        await _resale_service_markup(session, t, service, cfg),
    )


@router.callback_query(Svc.filter(F.action == "mute"))
async def toggle_alerts(call: CallbackQuery, session: AsyncSession, customer: Customer, t: Texts) -> None:
    """The customer turns its own expiry and data reminders off or on (SVC-15)."""
    customer.alerts_muted = not customer.alerts_muted
    await session.commit()
    await call.answer(t("alerts_muted") if customer.alerts_muted else t("alerts_unmuted"), show_alert=True)
    await list_services(call, session, customer, t)


@router.callback_query(Svc.filter(F.action == "cancel"))
async def cancel_service(
    call: CallbackQuery,
    callback_data: Svc,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
) -> None:
    """Deleting one's own service (SVC-14): what comes back, then a confirmation."""
    from paurubot.bot.callbacks import Svc as SvcData
    from paurubot.core import cancellation
    from paurubot.core.formatting import money

    service = await owned(session, customer, callback_data.id)
    if service is None or not cfg["self_delete_enabled"]:
        await call.answer(t("service_not_found"), show_alert=True)
        return
    if cfg.get("self_delete_require_approval") and await cancellation.pending_for_service(
        session, service.id
    ):
        await call.answer(t("cancel_request_pending"), show_alert=True)
        return
    await call.answer()
    refund = await cancellation.quote(session, customer, service)
    if cfg.get("self_delete_require_approval"):
        key = "cancel_request_confirm_refund" if refund else "cancel_request_confirm"
    else:
        key = "cancel_service_confirm_refund" if refund else "cancel_service_confirm"
    text = t(
        key,
        name=esc(service.label or service.panel_username),
        amount=money(refund),
    )
    await show(
        call,
        text,
        keyboards.confirm(
            t,
            SvcData(action="cancel_go", id=service.id).pack(),
            SvcData(action="view", id=service.id).pack(),
        ),
    )


@router.callback_query(Svc.filter(F.action == "cancel_go"))
async def cancel_service_go(
    call: CallbackQuery,
    callback_data: Svc,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
) -> None:
    from paurubot.core import cancellation
    from paurubot.core.formatting import money

    service = await owned(session, customer, callback_data.id)
    if service is None:
        await call.answer(t("service_not_found"), show_alert=True)
        return
    try:
        if cfg.get("self_delete_require_approval"):
            await cancellation.request_cancel(session, customer, service)
            await session.commit()
            await call.answer()
            await show(call, t("cancel_request_submitted"))
            return
        refund = await cancellation.cancel(session, customer, service)
    except cancellation.CancelError as exc:
        await session.rollback()
        await call.answer(t(exc.key), show_alert=True)
        return
    except PanelError:
        await session.rollback()
        await call.answer(t("panel_busy"), show_alert=True)
        return
    await session.commit()
    await call.answer()
    await show(
        call, t("cancel_service_done_refund", amount=money(refund)) if refund else t("cancel_service_done")
    )


@router.callback_query(Svc.filter(F.action == "report"))
async def report_problem(
    call: CallbackQuery, callback_data: Svc, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    """A customer's "it doesn't work": a ticket with the service's state attached, and an honest
    answer when its panel is already known to be down (SUP-05)."""
    from paurubot.core import service_report

    service = await owned(session, customer, callback_data.id)
    if service is None:
        await call.answer(t("service_not_found"), show_alert=True)
        return
    try:
        reported = await service_report.report(session, customer, service, t)
    except service_report.ReportError as exc:
        await call.answer(t(exc.key), show_alert=True)
        return
    await session.commit()
    await call.answer()
    await show(
        call, t("report_known_outage" if reported.panel_down else "report_sent", id=reported.ticket.id)
    )


async def _resale_service_markup(session: AsyncSession, t: Texts, service: Service, cfg: dict[str, Any]):  # type: ignore[no-untyped-def]
    from paurubot.core import resale

    return keyboards.service_kb(
        t,
        service,
        extras=await resale.listed_extras(session, service, service.shop_id, cfg),
        upgrade=bool(cfg["upgrade_enabled"]),
        move=bool(cfg["move_enabled"])
        and service.status in MOVABLE
        and not (service.panel and service.panel.national_mode),
        card=bool(cfg["info_card_enabled"]),
        cancel=bool(cfg["self_delete_enabled"]) and not (service.panel and service.panel.national_mode),
        link=customer_link(service, cfg),
        auto=_auto_offer(service, cfg),
    )


async def _send_wireguard(
    message: Message, session: AsyncSession, t: Texts, service: Service, config: str | None
) -> None:
    """A WireGuard service is a .conf file and its QR, not a link (PNL-08)."""
    if not config:
        await message.answer(t("wireguard_unavailable"))
        return
    from paurubot.foxima import services_ext as fx_svc

    name = esc(service.label or service.panel_username)
    panel = service.panel
    rendered = await fx_svc.render_delivery_file(
        session,
        shop_id=service.shop_id,
        target_key="wireguard",
        username=service.panel_username,
        payload_text=config,
        panel_id=panel.id if panel else None,
        panel_name=panel.name if panel else "",
        default_extension="conf",
    )
    await message.answer_document(
        BufferedInputFile(rendered.content, rendered.filename),
        caption=rendered.caption or t("wireguard_caption", name=name),
    )
    png = qr_png(config)
    if png is not None:
        await message.answer_photo(BufferedInputFile(png, "wireguard.png"))


@router.callback_query(Svc.filter(F.action == "links"))
async def links(
    call: CallbackQuery,
    callback_data: Svc,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
) -> None:
    service = await owned(session, customer, callback_data.id)
    if service is None:
        await call.answer(t("service_not_found"), show_alert=True)
        return
    await call.answer()
    if not isinstance(call.message, Message):
        return
    if service.panel is not None and service.panel.national_mode:
        from paurubot.core import national
        from paurubot.notifications import manual_delivery

        item = await national.replacement(session, service)
        if item is not None:
            await manual_delivery.send(customer, item, t("stock_ready"))
        else:
            await call.message.answer(t("national_no_replacement"))
        return
    kind = delivery_of(service.panel.kind if service.panel else None)
    if kind == "account":
        await show(
            call,
            service_card(t, service, None, rich=bool(cfg.get("rich_tables_enabled"))),
            await _resale_service_markup(session, t, service, cfg),
        )
        return
    items = await lifecycle.links(session, service)
    if kind == "wireguard":
        await _send_wireguard(call.message, session, t, service, items[0] if items else None)
        return
    if not items:
        await call.message.answer(
            t("links_empty", sub=esc(customer_link(service, cfg) or "-")), disable_web_page_preview=True
        )
        return
    body = "\n\n".join(f"<code>{esc(link)}</code>" for link in items[:12])
    from aiogram.utils.keyboard import InlineKeyboardBuilder

    from paurubot.panels.config_links import telegram_proxy

    kb = InlineKeyboardBuilder()
    for index, link in enumerate(items[:12], 1):
        if url := telegram_proxy(link):
            kb.button(text=t("open_telegram_proxy", index=index), url=url)
    await call.message.answer(
        t("links_header") + "\n\n" + body,
        disable_web_page_preview=True,
        reply_markup=kb.adjust(1).as_markup() if list(kb.buttons) else None,
    )


ALL_LIMIT = 100
ALL_FILE_LIMIT = 30
MESSAGE_ROOM = 3800


async def _all_services(session: AsyncSession, customer: Customer, limit: int) -> list[Service]:
    rows = await session.scalars(
        select(Service)
        .where(Service.customer_id == customer.id, Service.status != ServiceStatus.DELETED)
        .order_by(Service.id.desc())
        .limit(limit)
    )
    return list(rows)


@router.callback_query(Svc.filter(F.action == "all"))
async def all_links(
    call: CallbackQuery, session: AsyncSession, customer: Customer, t: Texts, cfg: dict[str, Any]
) -> None:
    """Every service's link in one message (SVC-17); a file when they don't fit in one."""
    items = await _all_services(session, customer, ALL_LIMIT)
    if not items:
        await call.answer(t("no_services"), show_alert=True)
        return
    await call.answer()
    if not isinstance(call.message, Message):
        return
    blocks: list[str] = []
    plain: list[str] = []
    for service in items:
        name = service.label or service.panel_username
        link = customer_link(service, cfg) or "-"
        blocks.append(f"{STATUS_ICON.get(service.status, '')} <b>{esc(name)}</b>\n<code>{esc(link)}</code>")
        plain.append(f"{name}\n{link}")
    kb = keyboards.single(t("btn_all_configs_file"), Svc(action="all_file").pack())
    text = t("all_links_header", count=len(items)) + "\n\n" + "\n\n".join(blocks)
    if len(text) <= MESSAGE_ROOM:
        await call.message.answer(text, reply_markup=kb, disable_web_page_preview=True)
        return
    from paurubot.foxima import services_ext as fx_svc

    rendered = await fx_svc.render_delivery_file(
        session,
        shop_id=customer.shop_id,
        target_key="all_links",
        username="links",
        payload_text="\n\n".join(plain),
    )
    await call.message.answer_document(
        BufferedInputFile(rendered.content, rendered.filename),
        caption=rendered.caption or t("all_links_file", count=len(items)),
        reply_markup=kb,
    )


@router.callback_query(Svc.filter(F.action == "all_file"))
async def all_configs_file(call: CallbackQuery, session: AsyncSession, customer: Customer, t: Texts) -> None:
    """Every config of every service, asked from the panels, in one file (SVC-17)."""
    items = await _all_services(session, customer, ALL_FILE_LIMIT)
    if not items:
        await call.answer(t("no_services"), show_alert=True)
        return
    await call.answer(t("all_configs_wait"))
    if not isinstance(call.message, Message):
        return
    parts: list[str] = []
    for service in items:
        if delivery_of(service.panel.kind if service.panel else None) != "subscription":
            continue  # WireGuard files and panel logins are sent from the service itself
        if not service.subscription_url:
            continue
        try:
            links = await lifecycle.links(session, service)
        except Exception:  # one unreachable panel must not cost the customer the rest
            log.warning("links for service %s failed", service.id)
            continue
        if links:
            parts.append(f"# {service.label or service.panel_username}\n" + "\n".join(links))
    if not parts:
        await call.message.answer(t("all_configs_empty"))
        return
    from paurubot.foxima import services_ext as fx_svc

    rendered = await fx_svc.render_delivery_file(
        session,
        shop_id=customer.shop_id,
        target_key="all_configs",
        username="configs",
        payload_text="\n\n".join(parts),
    )
    await call.message.answer_document(
        BufferedInputFile(rendered.content, rendered.filename),
        caption=rendered.caption or t("all_configs_caption", count=len(parts)),
    )


@router.callback_query(Svc.filter(F.action == "qr"))
async def qr(
    call: CallbackQuery,
    callback_data: Svc,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
) -> None:
    service = await owned(session, customer, callback_data.id)
    if service is not None and service.panel and service.panel.national_mode:
        await call.answer(t("national_service_notice"), show_alert=True)
        return
    kind = delivery_of(service.panel.kind if service is not None and service.panel else None)
    if service is not None and kind == "account":
        await call.answer(t("account_no_qr"), show_alert=True)
        return
    if service is not None and kind == "wireguard":
        await call.answer()
        if isinstance(call.message, Message):
            items = await lifecycle.links(session, service)
            await _send_wireguard(call.message, session, t, service, items[0] if items else None)
        return
    link = customer_link(service, cfg) if service is not None else None
    if service is None or not link:
        await call.answer(t("service_not_found"), show_alert=True)
        return
    await call.answer()
    if isinstance(call.message, Message):
        from paurubot.bot.views import build_qr_photo

        built = await build_qr_photo(t, service, link, cfg)
        if built is None:
            await call.message.answer(t("qr_too_long"))
        else:
            await call.message.answer_photo(BufferedInputFile(built[0], "qr.png"), caption=built[1])


@router.callback_query(Svc.filter(F.action == "card"))
async def info_card(
    call: CallbackQuery,
    callback_data: Svc,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
) -> None:
    """A picture of the service with usage, days left and the QR (BOT-06)."""
    service = await owned(session, customer, callback_data.id)
    if service is None or not cfg["info_card_enabled"]:
        await call.answer(t("service_not_found"), show_alert=True)
        return
    await call.answer()
    if not isinstance(call.message, Message):
        return
    kind = delivery_of(service.panel.kind if service.panel else None)
    national = bool(service.panel and service.panel.national_mode)
    scan: str | None = None if national else customer_link(service, cfg)
    if kind == "account" or national:
        scan = None
    elif kind == "wireguard":
        items = await lifecycle.links(session, service)
        scan = items[0] if items else None
    try:
        image = await infocard.make(t, service, scan, cfg, call.bot)
    except (OSError, ValueError) as exc:
        log.warning("info card for service %s failed: %s", service.id, exc)
        await call.message.answer(t("infocard_failed"))
        return
    name = esc(service.label or service.panel_username)
    await call.message.answer_photo(
        BufferedInputFile(image, "card.png"), caption=t("infocard_caption", name=name)
    )


@router.callback_query(Svc.filter(F.action == "revoke"))
async def revoke_ask(
    call: CallbackQuery, callback_data: Svc, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    service = await owned(session, customer, callback_data.id)
    if service is None:
        await call.answer(t("service_not_found"), show_alert=True)
        return
    await call.answer()
    await show(
        call,
        t("revoke_confirm"),
        keyboards.confirm(
            t, Svc(action="revoke_yes", id=service.id).pack(), Svc(action="view", id=service.id).pack()
        ),
    )


@router.callback_query(Svc.filter(F.action == "revoke_yes"))
async def revoke(
    call: CallbackQuery,
    callback_data: Svc,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
) -> None:
    service = await owned(session, customer, callback_data.id)
    if service is None:
        await call.answer(t("service_not_found"), show_alert=True)
        return
    try:
        async with lifecycle.exclusive(session, service):  # SEC-F09
            await lifecycle.revoke(session, service)
    except lifecycle.ServiceBusy:
        await session.rollback()
        await call.answer(t("service_busy"), show_alert=True)
        return
    except PanelError as exc:
        # The update middleware commits after the handler: drop whatever was half changed.
        await session.rollback()
        log.warning("revoke failed for service %s: %s", service.id, exc)
        await call.answer(t("panel_error"), show_alert=True)
        return
    await session.commit()
    await call.answer(t("revoked"))
    await show(
        call,
        service_card(t, service, customer_link(service, cfg), rich=bool(cfg.get("rich_tables_enabled"))),
        await _resale_service_markup(session, t, service, cfg),
    )


@router.callback_query(Svc.filter(F.action == "rename"))
async def rename_ask(
    call: CallbackQuery,
    callback_data: Svc,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    state: FSMContext,
) -> None:
    service = await owned(session, customer, callback_data.id)
    if service is None:
        await call.answer(t("service_not_found"), show_alert=True)
        return
    await call.answer()
    await state.set_state(ServiceStates.rename)
    await state.update_data(service_id=service.id)
    if isinstance(call.message, Message):
        await call.message.answer(t("ask_new_label"), reply_markup=keyboards.cancel(t))


@router.message(ServiceStates.rename, F.text)
async def rename(
    message: Message,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
    staff: Any,
    state: FSMContext,
) -> None:
    data = await state.get_data()
    service = await owned(session, customer, int(data.get("service_id") or 0))
    await state.clear()
    if service is None:
        await message.answer(t("service_not_found"), reply_markup=menu(t, cfg, staff))
        return
    service.label = (message.text or "").strip()[:48] or None
    await message.answer(t("label_saved"), reply_markup=menu(t, cfg, staff))
    await message.answer(
        service_card(t, service, customer_link(service, cfg), rich=bool(cfg.get("rich_tables_enabled"))),
        reply_markup=await _resale_service_markup(session, t, service, cfg),
        disable_web_page_preview=True,
    )


# --- auto-renewal (F-02) ---------------------------------------------------------


async def _auto_menu(
    call: CallbackQuery,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
    service: Service,
) -> None:
    from paurubot.bot.routers.shop import priced
    from paurubot.core import catalog

    plans: list[tuple[Plan, int]] = []
    if _renewable(service):
        offered = await catalog.plans_for_service(session, customer.shop_id, customer, service)
        usable = [p for p in offered if p.renewable and p.delivery != "stock"][:8]
        plans = await priced(session, usable, customer)
    gb_price, day_price = service_extras(cfg, service)
    found = auto_renew.rule(service)
    stopped = bool(found and found.get("stopped"))
    lines = [t("auto_renew_title", name=esc(service.label or service.panel_username)), t("auto_renew_help")]
    if found is None:
        lines.append(t("auto_renew_state_off"))
    elif stopped:
        lines.append(t("auto_renew_state_stopped"))
    else:
        if found["mode"] == "renew":
            plan = await session.get(Plan, int(found["plan_id"]))
            lines.append(t("auto_renew_state_plan", plan=esc(plan.title if plan else f"#{found['plan_id']}")))
        else:
            if found.get("gb"):
                lines.append(t("auto_renew_state_gb", value=int(found["gb"])))
            if found.get("days"):
                lines.append(t("auto_renew_state_days", value=int(found["days"])))
        if found.get("short"):
            lines.append(t("auto_renew_state_short"))
    if not plans and gb_price is None and day_price is None:
        lines.append(t("auto_renew_nothing"))
    await show(
        call,
        "\n\n".join(lines),
        keyboards.auto_renew_kb(
            t,
            service.id,
            plans,
            gb_options=auto_renew.GB_OPTIONS if gb_price is not None else (),
            day_options=auto_renew.DAY_OPTIONS if day_price is not None else (),
            chosen=None if stopped else found,
            removable=found is not None,
        ),
    )


@router.callback_query(Svc.filter(F.action == "auto"))
async def auto_view(
    call: CallbackQuery,
    callback_data: Svc,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
) -> None:
    service = await owned(session, customer, callback_data.id)
    if service is None or service.is_trial:
        await call.answer(t("service_not_found"), show_alert=True)
        return
    await call.answer()
    await _auto_menu(call, session, customer, t, cfg, service)


@router.callback_query(Svc.filter(F.action.in_({"auto_plan", "auto_gb", "auto_days", "auto_off"})))
async def auto_set(
    call: CallbackQuery,
    callback_data: Svc,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
) -> None:
    service = await owned(session, customer, callback_data.id)
    if service is None or service.is_trial:
        await call.answer(t("service_not_found"), show_alert=True)
        return
    action, value = callback_data.action, max(0, callback_data.value)
    note = "auto_renew_saved"
    try:
        if action == "auto_off":
            await auto_renew.disable(session, service)
            note = "auto_renew_disabled"
        elif action == "auto_plan":
            await auto_renew.enable(session, service, plan_id=value)
        elif value == 0:
            await auto_renew.drop_part(session, service, "gb" if action == "auto_gb" else "days")
        elif action == "auto_gb":
            await auto_renew.enable(session, service, gb=value)
        else:
            await auto_renew.enable(session, service, days=value)
    except OrderError as exc:
        await session.rollback()
        await call.answer(error_text(t, exc.key, exc.params), show_alert=True)
        return
    await session.commit()
    if auto_renew.rule(service) is None:
        note = "auto_renew_disabled"
    await call.answer(t(note))
    await _auto_menu(call, session, customer, t, cfg, service)


@router.callback_query(Svc.filter(F.action.startswith("layout")), F.message.chat.type == "private")
async def layout_settings(
    call: CallbackQuery, callback_data: Svc, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    from paurubot.bot.service_layout import controls, layout

    active = bool(
        await session.scalar(
            select(Service.id)
            .where(Service.customer_id == customer.id, Service.status == ServiceStatus.ACTIVE)
            .limit(1)
        )
    )
    prefs = await layout(
        customer, callback_data.action.removeprefix("layout_"), callback_data.value, active=active
    )
    await call.answer()
    await show(call, t("layout_title") if active else t("layout_inactive"), controls(t, prefs, active))
