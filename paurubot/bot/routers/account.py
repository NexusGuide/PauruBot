"""Trials, referrals, reseller applications and support tickets."""

from __future__ import annotations

from typing import Any

from aiogram import Bot, F, Router
from aiogram.filters import Command, CommandObject
from aiogram.fsm.context import FSMContext
from aiogram.fsm.state import State, StatesGroup
from aiogram.types import (
    BufferedInputFile,
    CallbackQuery,
    InlineKeyboardButton,
    InlineKeyboardMarkup,
    Message,
)
from aiogram.utils.keyboard import InlineKeyboardBuilder
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.bot import keyboards
from paurubot.bot.callbacks import Nav
from paurubot.bot.callbacks import Ticket as TicketCb
from paurubot.bot.routers.start import menu
from paurubot.bot.states import ResellerStates, TicketStates
from paurubot.bot.utils import Btn, show
from paurubot.core import customers, marketing, tickets, trials
from paurubot.core.formatting import esc, jdate
from paurubot.db.models import ApplicationStatus, Customer, ResellerApplication, Ticket, TicketStatus
from paurubot.db.models import Shop as ShopRow
from paurubot.i18n import Texts
from paurubot.worker import queue

router = Router(name="account")


def marketing_keyboard(t: Texts, opt_out: bool) -> InlineKeyboardMarkup:
    return InlineKeyboardMarkup(
        inline_keyboard=[
            [
                InlineKeyboardButton(
                    text=t("marketing_enable" if opt_out else "marketing_disable"),
                    callback_data="marketing:on" if opt_out else "marketing:off",
                )
            ]
        ]
    )


class Advanced(StatesGroup):
    text = State()


def advanced_keyboard(t: Texts, customer: Customer) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    from paurubot.bot.callbacks import Svc

    kb.button(text=t("layout_title"), callback_data=Svc(action="layout"))
    kb.button(text=t("qr_create_text"), callback_data="advanced:qr")
    kb.attach(InlineKeyboardBuilder.from_markup(marketing_keyboard(t, customer.marketing_opt_out)))
    kb.button(text=t("btn_back"), callback_data=Nav(to="home"))
    kb.adjust(1)
    return kb.as_markup()


@router.message(Command("advanced"), F.chat.type == "private")
async def advanced_menu(message: Message, state: FSMContext, t: Texts, customer: Customer) -> None:
    await state.clear()
    await message.answer(t("advanced_menu"), reply_markup=advanced_keyboard(t, customer))


@router.callback_query(F.data == "advanced:qr", F.message.chat.type == "private")
async def qr_prompt(call: CallbackQuery, state: FSMContext, t: Texts) -> None:
    await call.answer()
    if isinstance(call.message, Message):
        await state.clear()
        await state.set_state(Advanced.text)
        await call.message.answer(t("qr_prompt_text"))


@router.message(Command("qr"), F.chat.type == "private")
async def qr_command(
    message: Message, state: FSMContext, t: Texts, customer: Customer, command: CommandObject
) -> None:
    await state.clear()
    await state.set_state(Advanced.text)
    await render_text_qr(message, state, t, customer, command.args)


@router.message(Advanced.text, F.chat.type == "private", ~F.text.startswith("/"))
async def qr_input(message: Message, state: FSMContext, t: Texts, customer: Customer) -> None:
    await render_text_qr(message, state, t, customer, message.text)


async def render_text_qr(
    message: Message, state: FSMContext, t: Texts, customer: Customer, text: str | None
) -> None:
    from asyncio import to_thread

    from paurubot.bot.views import qr_png

    if not text or not text.strip() or len(text) > 512:
        await message.answer(t("qr_prompt_text"))
        return
    png = await to_thread(qr_png, text)
    if not png:
        await message.answer(t("qr_prompt_text"))
        return
    await message.answer_photo(
        BufferedInputFile(png, filename="qr.png"),
        caption=t("advanced_menu"),
        reply_markup=advanced_keyboard(t, customer),
    )
    await state.clear()


def marketing_text(t: Texts, opt_out: bool) -> str:
    return t("marketing_off" if opt_out else "marketing_on") + "\n\n" + t("marketing_hint")


@router.message(Command("marketing", "stop_ads", "start_ads"), F.chat.type == "private")
async def marketing_preferences(
    message: Message, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    command = (message.text or "").split()[0].split("@")[0]
    if command in {"/stop_ads", "/start_ads"}:
        await marketing.set_preference(session, customer, opt_out=command == "/stop_ads", source="bot")
        await session.commit()
    await message.answer(
        marketing_text(t, customer.marketing_opt_out),
        reply_markup=marketing_keyboard(t, customer.marketing_opt_out),
    )


@router.callback_query(F.data.in_({"marketing:on", "marketing:off"}))
async def marketing_choice(
    callback: CallbackQuery, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    if not isinstance(callback.message, Message) or callback.message.chat.type != "private":
        await callback.answer()
        return
    await marketing.set_preference(session, customer, opt_out=callback.data == "marketing:off", source="bot")
    await session.commit()
    # answer rather than edit: replaying an identical choice must not fail "message not modified".
    await callback.answer(t("marketing_saved"))
    await callback.message.answer(
        marketing_text(t, customer.marketing_opt_out),
        reply_markup=marketing_keyboard(t, customer.marketing_opt_out),
    )


@router.message(Btn("btn_trial"))
async def trial(message: Message, session: AsyncSession, customer: Customer, t: Texts) -> None:
    reason = await trials.eligibility(session, customer)
    if reason:
        await message.answer(t(reason))
        return
    from paurubot.bot.routers.foxima import send_section_banner

    await send_section_banner(message, session, shop_id=customer.shop_id, section_id="trial")
    _, rules = await trials.effective_rules(session, customer.shop_id)
    if rules.get("trial_choose_panel"):
        panels = await trials.options(session, customer)
        if len(panels) > 1:
            await message.answer(t("trial_choose_panel"), reply_markup=keyboards.trial_panels_kb(t, panels))
            return
    try:
        await trials.request(session, customer)
    except trials.TrialError as exc:
        await session.rollback()
        await message.answer(t(exc.key))
        return
    await session.commit()
    await message.answer(t("trial_processing"))


@router.callback_query(Nav.filter(F.to == "trial"))
async def trial_pick_panel(
    call: CallbackQuery,
    callback_data: Nav,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
) -> None:
    try:
        await trials.request(session, customer, panel_id=callback_data.arg or None)
    except trials.TrialError as exc:
        await session.rollback()
        await call.answer(t(exc.key), show_alert=True)
        return
    await session.commit()
    await call.answer()
    await show(call, t("trial_processing"), None)


@router.message(Btn("btn_referral"))
async def referral(
    message: Message,
    session: AsyncSession,
    shop: ShopRow,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
    bot: Bot,
) -> None:
    if not cfg["referral_enabled"]:
        await message.answer(t("referral_disabled"))
        return
    username = shop.bot_username or (await bot.me()).username
    link = f"https://t.me/{username}?start=ref_{customer.telegram_id}"
    text, markup = await referral_screen(session, customer, t, cfg, link)
    banner = str(cfg.get("referral_banner_text") or "").strip()
    if banner:
        text = f"{text}\n\n{banner}"
    await message.answer(text, reply_markup=markup, disable_web_page_preview=True)


def reward_label(t: Texts, info: dict[str, Any]) -> str:
    reward = info["reward"]
    if reward["plan_title"]:
        return esc(str(reward["plan_title"]))
    return t("referral_config_size", gb=reward["gb"], days=reward["days"])


async def referral_screen(
    session: AsyncSession, customer: Customer, t: Texts, cfg: dict[str, Any], link: str
) -> tuple[str, InlineKeyboardMarkup | None]:
    """The invite text: the cash share, a reward config with its progress, or both."""
    from paurubot.core import referral_rewards

    count = await customers.referral_count(session, customer.id)
    if not referral_rewards.config_on(cfg):
        return t("referral_text", link=link, count=count, percent=cfg["referral_percent"]), None
    lines = [t("referral_head", link=link, count=count)]
    if referral_rewards.cash_on(cfg):
        lines.append(t("referral_cash_line", percent=cfg["referral_percent"]))
    given = await referral_rewards.reward(session, customer.shop_id, cfg)
    info = referral_rewards.view(await referral_rewards.status(session, customer, cfg), given)
    markup = None
    if given is not None:
        rule = (
            "referral_config_rule_join" if cfg["referral_config_counts"] == "join" else "referral_config_rule"
        )
        lines.append(t(rule, every=info["every"], reward=reward_label(t, info)))
        lines.append(t("referral_config_progress", progress=info["progress"], every=info["every"]))
        if info["available"]:
            lines.append(t("referral_config_available", available=info["available"]))
            markup = InlineKeyboardMarkup(
                inline_keyboard=[
                    [
                        InlineKeyboardButton(
                            text=t("btn_referral_claim"), callback_data=Nav(to="ref_claim").pack()
                        )
                    ]
                ]
            )
    return "\n\n".join(lines), markup


@router.callback_query(Nav.filter(F.to == "ref_claim"))
async def referral_claim(
    call: CallbackQuery,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
) -> None:
    """Take one reward config for counted invites; it arrives like any purchase."""
    from paurubot.core import referral_rewards

    try:
        await referral_rewards.claim(session, customer, cfg)
    except referral_rewards.RewardError as exc:
        await session.rollback()
        await call.answer(t(exc.key), show_alert=True)
        return
    await session.commit()
    await call.answer()
    if isinstance(call.message, Message):
        await call.message.edit_reply_markup(reply_markup=None)
        await call.message.answer(t("referral_config_claimed"))


@router.message(Btn("btn_reseller"))
async def reseller(
    message: Message,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
    state: FSMContext,
) -> None:
    from paurubot.bot.routers.reseller import show_hub

    await state.clear()
    if cfg.get("own_bot"):  # a customer's dedicated bot only sells; no resellers there (OPB)
        await message.answer(t("unknown_command"))
        return
    if await show_hub(message, session, customer, t):  # an active reseller gets its own panel (TEN-13)
        return
    from paurubot.bot.routers.reseller import membership_offer_message

    if await membership_offer_message(message, session, customer, t, cfg):  # TEN-16
        return
    if not cfg["reseller_applications_enabled"]:
        await message.answer(t("reseller_closed"))
        return
    pending = await session.scalar(
        select(ResellerApplication.id).where(
            ResellerApplication.customer_id == customer.id,
            ResellerApplication.status == ApplicationStatus.PENDING,
        )
    )
    if pending:
        await message.answer(t("reseller_application_pending"))
        return
    await state.set_state(ResellerStates.application)
    await message.answer(t("reseller_ask"), reply_markup=keyboards.cancel(t))


@router.message(ResellerStates.application, F.text)
async def reseller_application(
    message: Message,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
    staff: Any,
    state: FSMContext,
) -> None:
    application = ResellerApplication(
        shop_id=customer.shop_id, customer_id=customer.id, text=(message.text or "")[:1000]
    )
    session.add(application)
    await session.flush()
    await queue.enqueue(
        session,
        "notify",
        "reseller_application",
        {"application_id": application.id},
        shop_id=customer.shop_id,
    )
    await state.clear()
    await message.answer(t("reseller_application_sent"), reply_markup=menu(t, cfg, staff))


# --- tickets ------------------------------------------------------------------


def _tickets_miniapp_url(cfg: dict[str, Any] | None) -> str | None:
    if not (cfg or {}).get("ticket_miniapp_only"):
        return None
    from paurubot.config import get_settings

    base = get_settings().public_url.rstrip("/")
    return f"{base}/app/tickets" if base.startswith("https://") else None


async def show_tickets(
    event: Message | CallbackQuery,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any] | None = None,
) -> None:
    miniapp_url = _tickets_miniapp_url(cfg)
    items = [] if miniapp_url else await tickets.for_customer(session, customer)
    support = t.context.get("support")
    header = t("tickets_miniapp_header") if miniapp_url else t("tickets_header")
    text = header + (("\n" + t("support_contact", support=support)) if support else "")
    faq = (cfg or {}).get("support_faq") or []
    await show(
        event,
        text,
        keyboards.tickets_kb(
            t,
            items,
            has_faq=bool(faq),
            miniapp_url=miniapp_url,
            intake=(cfg or {}).get("ticket_intake", True),
        ),
    )


@router.message(Btn("btn_tickets"))
async def tickets_entry(
    message: Message,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
    state: FSMContext,
) -> None:
    await state.clear()
    from paurubot.bot.routers.foxima import send_section_banner

    await send_section_banner(message, session, shop_id=customer.shop_id, section_id="support")
    await show_tickets(message, session, customer, t, cfg)


@router.callback_query(TicketCb.filter(F.action == "list"))
async def tickets_list(
    call: CallbackQuery, session: AsyncSession, customer: Customer, t: Texts, cfg: dict[str, Any]
) -> None:
    await call.answer()
    await show_tickets(call, session, customer, t, cfg)


@router.callback_query(TicketCb.filter(F.action == "faq"))
async def ticket_faq(call: CallbackQuery, t: Texts, cfg: dict[str, Any]) -> None:
    faq = cfg.get("support_faq") or []
    if not faq:
        await call.answer(t("support_faq_empty"), show_alert=True)
        return
    await call.answer()
    miniapp_url = _tickets_miniapp_url(cfg)
    await show(call, t("support_faq_header"), keyboards.support_faq_kb(t, faq, miniapp_url=miniapp_url))


@router.callback_query(TicketCb.filter(F.action == "faq_item"))
async def ticket_faq_item(
    call: CallbackQuery, callback_data: TicketCb, t: Texts, cfg: dict[str, Any]
) -> None:
    faq = cfg.get("support_faq") or []
    if not 0 <= callback_data.id < len(faq):
        await ticket_faq(call, t, cfg)
        return
    await call.answer()
    item = faq[callback_data.id]
    text = f"<b>{esc(str(item.get('q') or ''))}</b>\n\n{esc(str(item.get('a') or ''))}"
    kb = InlineKeyboardBuilder()
    btn_text = str(item.get("btn_text") or "").strip()
    btn_url = str(item.get("btn_url") or "").strip()
    if btn_text and btn_url.startswith("https://"):
        kb.row(InlineKeyboardButton(text=btn_text[:40], url=btn_url))
    miniapp_url = _tickets_miniapp_url(cfg)
    if miniapp_url:
        from aiogram.types import WebAppInfo

        kb.row(InlineKeyboardButton(text=t("btn_tickets_miniapp"), web_app=WebAppInfo(url=miniapp_url)))
    else:
        kb.row(
            InlineKeyboardButton(
                text=t("btn_ticket_continue"), callback_data=TicketCb(action="new_direct").pack()
            )
        )
    kb.row(
        InlineKeyboardButton(text=t("btn_back_faq"), callback_data=TicketCb(action="faq").pack()),
        InlineKeyboardButton(text=t("btn_back"), callback_data=TicketCb(action="list").pack()),
    )
    await show(call, text, kb.as_markup())


@router.callback_query(TicketCb.filter(F.action == "new"))
async def ticket_new(
    call: CallbackQuery,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
    state: FSMContext,
) -> None:
    await call.answer()
    await state.clear()
    miniapp_url = _tickets_miniapp_url(cfg)
    faq = cfg.get("support_faq") or []
    if faq:
        await show(call, t("support_faq_header"), keyboards.support_faq_kb(t, faq, miniapp_url=miniapp_url))
        return
    if miniapp_url:
        await show_tickets(call, session, customer, t, cfg)
        return
    desks = await tickets.departments(session, customer.shop_id)
    if desks:  # the customer picks who the ticket is for (F-14)
        await show(call, t("ticket_ask_department"), keyboards.departments_kb(t, desks))
        return
    await _ask_subject(call, t, state)


@router.callback_query(TicketCb.filter(F.action == "new_direct"))
async def ticket_new_direct(
    call: CallbackQuery,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
    state: FSMContext,
) -> None:
    await call.answer()
    await state.clear()
    if _tickets_miniapp_url(cfg):
        await show_tickets(call, session, customer, t, cfg)
        return
    desks = await tickets.departments(session, customer.shop_id)
    if desks:
        await show(call, t("ticket_ask_department"), keyboards.departments_kb(t, desks))
        return
    await _ask_subject(call, t, state)


async def _ask_subject(call: CallbackQuery, t: Texts, state: FSMContext) -> None:
    await state.set_state(TicketStates.subject)
    if isinstance(call.message, Message):
        await call.message.answer(t("ticket_ask_subject"), reply_markup=keyboards.cancel(t))


@router.callback_query(TicketCb.filter(F.action == "dept"))
async def ticket_department(
    call: CallbackQuery,
    callback_data: TicketCb,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    state: FSMContext,
) -> None:
    desk = await tickets.department(session, customer.shop_id, callback_data.id)
    if desk is None:
        await call.answer(t("ticket_department_unknown"), show_alert=True)
        return
    await call.answer()
    await state.clear()
    await state.update_data(department_id=desk.id)
    await _ask_subject(call, t, state)


def _ticket_prompt(t: Texts, cfg: dict[str, Any]) -> str:
    limit = cfg.get("ticket_body_max", 3500)
    if not cfg.get("ticket_files_enabled", True):
        return t("ticket_prompt_text", limit=limit)
    return t("ticket_prompt_media", limit=limit, size=cfg.get("ticket_file_mb", 4))


@router.message(TicketStates.subject, F.text)
async def ticket_subject(message: Message, t: Texts, state: FSMContext, cfg: dict[str, Any]) -> None:
    subject = (message.text or "").strip()
    if not 1 <= len(subject) <= 128:
        await message.answer(t("ticket_bad_subject"))
        return
    await state.update_data(subject=subject)
    await state.set_state(TicketStates.message)
    await message.answer(_ticket_prompt(t, cfg))


async def _own_ticket(session: AsyncSession, customer: Customer, ticket_id: int) -> Ticket | None:
    ticket = await session.get(Ticket, ticket_id)
    return ticket if ticket is not None and ticket.customer_id == customer.id else None


def _attachment(message: Message) -> tuple[str | None, str | None]:
    if message.photo:
        return message.photo[-1].file_id, "photo"
    if message.document:
        return message.document.file_id, "document"
    return None, None


@router.message(TicketStates.message)
@router.message(TicketStates.reply)
async def ticket_message(
    message: Message,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
    staff: Any,
    state: FSMContext,
) -> None:
    file_id, kind = _attachment(message)
    text = (message.text or message.caption or "").strip() or None
    if not text and not file_id:
        await message.answer(_ticket_prompt(t, cfg))
        return
    data = await state.get_data()
    try:
        await session.refresh(customer, ["id"], with_for_update=True)
        media = message.photo[-1] if message.photo else message.document
        size = media.file_size if media else None
        if media and size is None:
            raise tickets.TicketError("ticket_file_too_large")
        await tickets.check_submission(
            session,
            customer,
            cfg,
            opening=not data.get("ticket_id"),
            text=text,
            size=size,
        )
        if data.get("ticket_id"):
            ticket = await _own_ticket(session, customer, int(data["ticket_id"]))
            if ticket is None:
                raise tickets.TicketError("ticket_not_found")
            await session.refresh(ticket, with_for_update=True)
            await tickets.prepare_reply(session, ticket, cfg)
        else:
            ticket = await tickets.open_ticket(
                session,
                customer,
                data.get("subject") or "-",
                open_limit=cfg.get("ticket_open_limit", 3),
                department_id=int(data["department_id"]) if data.get("department_id") else None,
            )
        await tickets.add_message(
            session,
            ticket,
            author_type="customer",
            author_id=customer.id,
            text=text,
            attachment_file_id=file_id,
            attachment_kind=kind,
        )
    except tickets.TicketError as exc:
        if exc.key in {"ticket_body_long", "ticket_file_too_large", "ticket_files_disabled"}:
            await message.answer(t(exc.key), reply_markup=keyboards.cancel(t))
            return
        await state.clear()
        await message.answer(t(exc.key), reply_markup=menu(t, cfg, staff))
        return
    await queue.enqueue(
        session, "notify", "ticket_new_message", {"ticket_id": ticket.id}, shop_id=customer.shop_id
    )
    await state.clear()
    await message.answer(t("ticket_sent", id=ticket.id), reply_markup=menu(t, cfg, staff))


@router.callback_query(TicketCb.filter(F.action == "view"))
async def ticket_view(
    call: CallbackQuery,
    cfg: dict[str, Any],
    callback_data: TicketCb,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
) -> None:
    ticket = await _own_ticket(session, customer, callback_data.id)
    if ticket is None:
        await call.answer(t("ticket_not_found"), show_alert=True)
        return
    await call.answer()
    from paurubot.bot.rich_ticket import conversation

    entries: list[tuple[str, str]] = []
    from paurubot.bot.ticket_live import display, transcript

    lines = [
        t(
            "ticket_title",
            id=ticket.id,
            subject=esc(ticket.subject),
            status=t(f"ticket_status_{ticket.status.value}"),
        )
    ]
    for item in await tickets.messages(session, ticket.id):
        who = t("ticket_you") if item.author_type == "customer" else t("ticket_support")
        body = esc(item.text or "") + (" 📎" if item.attachment_file_id else "")
        entries.append(
            (
                f"{who} · {jdate(item.created_at, with_time=True)}",
                (item.text or "") + (" 📎" if item.attachment_file_id else ""),
            )
        )
        lines.append(f"<b>{who}</b> · {jdate(item.created_at, with_time=True)}\n{body}")
    await display(
        session,
        call,
        ticket,
        "customer",
        transcript(lines),
        keyboards.ticket_kb(
            t, ticket.id, ticket.status.value == "closed", can_reopen=tickets.can_reopen(ticket, cfg)
        ),
        rich_options={
            "payload": conversation(
                f"#{ticket.id} · {ticket.subject} · {t(f'ticket_status_{ticket.status.value}')}",
                entries,
                t.locale == "fa",
            )
        }
        if len("\n\n".join(lines)) <= 3900
        else {},
    )


@router.callback_query(TicketCb.filter(F.action == "reply"))
async def ticket_reply(
    call: CallbackQuery,
    callback_data: TicketCb,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    state: FSMContext,
    cfg: dict[str, Any],
) -> None:
    ticket = await _own_ticket(session, customer, callback_data.id)
    if ticket is None:
        await call.answer(t("ticket_not_found"), show_alert=True)
        return
    if ticket.status == TicketStatus.CLOSED and not tickets.can_reopen(ticket, cfg):
        await call.answer(t("ticket_closed"), show_alert=True)
        return
    await call.answer()
    await state.set_state(TicketStates.reply)
    await state.update_data(ticket_id=ticket.id)
    if isinstance(call.message, Message):
        await call.message.answer(_ticket_prompt(t, cfg), reply_markup=keyboards.cancel(t))


@router.callback_query(TicketCb.filter(F.action == "close"))
async def ticket_close(
    call: CallbackQuery, callback_data: TicketCb, session: AsyncSession, customer: Customer, t: Texts
) -> None:
    ticket = await _own_ticket(session, customer, callback_data.id)
    if ticket is None:
        await call.answer(t("ticket_not_found"), show_alert=True)
        return
    await tickets.close(session, ticket)
    await call.answer(t("ticket_closed_ok"))
    await show_tickets(call, session, customer, t)
