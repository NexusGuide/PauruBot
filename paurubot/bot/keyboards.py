from __future__ import annotations

from collections.abc import Sequence
from typing import Any

from aiogram.types import (
    InlineKeyboardButton,
    InlineKeyboardMarkup,
    KeyboardButton,
    ReplyKeyboardMarkup,
)
from aiogram.utils.keyboard import InlineKeyboardBuilder

from paurubot.bot.callbacks import Lang, Nav, Pay, Shop, Svc, Ticket, Wallet
from paurubot.core.formatting import money
from paurubot.db.models import Category, ForcedChannel, Location, Panel, Plan, Service, ServiceStatus
from paurubot.i18n import Texts

STATUS_ICON = {
    ServiceStatus.PENDING: "⏳",
    ServiceStatus.ACTIVE: "🟢",
    ServiceStatus.ON_HOLD: "🟡",
    ServiceStatus.LIMITED: "🟠",
    ServiceStatus.EXPIRED: "🔴",
    ServiceStatus.DISABLED: "⚪️",
    ServiceStatus.DELETED: "⚫️",
}

MENU_KEYS = (
    "btn_buy",
    "btn_services",
    "btn_wallet",
    "btn_trial",
    "btn_referral",
    "btn_reseller",
    "btn_tickets",
    "btn_guide",
    "btn_apps",
    "btn_language",
    "btn_miniapp",
    "btn_admin",
)


def cancel(t: Texts) -> ReplyKeyboardMarkup:
    return ReplyKeyboardMarkup(keyboard=[[KeyboardButton(text=t("btn_cancel"))]], resize_keyboard=True)


def share_phone(t: Texts) -> ReplyKeyboardMarkup:
    return ReplyKeyboardMarkup(
        keyboard=[[KeyboardButton(text=t("btn_share_phone"), request_contact=True)]],
        resize_keyboard=True,
        one_time_keyboard=True,
    )


def join(t: Texts, channels: Sequence[ForcedChannel]) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    for channel in channels:
        kb.row(InlineKeyboardButton(text=channel.title, url=channel.url))
    kb.row(InlineKeyboardButton(text=t("btn_joined"), callback_data=Nav(to="joined").pack()))
    return kb.as_markup()


def terms(t: Texts, *, reseller: bool = False) -> InlineKeyboardMarkup:
    to = "rterms" if reseller else "terms"
    return InlineKeyboardMarkup(
        inline_keyboard=[[InlineKeyboardButton(text=t("btn_accept_terms"), callback_data=Nav(to=to).pack())]]
    )


def languages(t: Texts, enabled: Sequence[str]) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    for code in enabled:
        kb.button(text=t(f"lang_{code}"), callback_data=Lang(code=code))
    kb.adjust(2)
    return kb.as_markup()


def single(text: str, callback_data: str) -> InlineKeyboardMarkup:
    return InlineKeyboardMarkup(
        inline_keyboard=[[InlineKeyboardButton(text=text, callback_data=callback_data)]]
    )


def url_button(text: str, url: str) -> InlineKeyboardMarkup:
    return InlineKeyboardMarkup(inline_keyboard=[[InlineKeyboardButton(text=text, url=url)]])


def back(t: Texts, callback: str, label: str = "btn_back") -> InlineKeyboardMarkup:
    return InlineKeyboardMarkup(
        inline_keyboard=[[InlineKeyboardButton(text=t(label), callback_data=callback)]]
    )


def trial_panels_kb(t: Texts, panels: Sequence[Panel]) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    for panel in panels:
        loc = panel.location if "location" in panel.__dict__ and panel.location is not None else None
        if loc is not None:
            prefix = f"{loc.flag} {t.location_name(loc.title)}" if loc.flag else t.location_name(loc.title)
            label = f"{prefix} · {panel.name}" if panel.name != loc.title else prefix
        else:
            label = panel.name
        kb.button(text=label[:60], callback_data=Nav(to="trial", arg=panel.id))
    kb.adjust(2)
    kb.row(InlineKeyboardButton(text=t("btn_cancel"), callback_data=Nav(to="home").pack()))
    return kb.as_markup()


def locations_kb(t: Texts, items: Sequence[Location]) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    for loc in items:
        label = f"{loc.flag} {t.location_name(loc.title)}" if loc.flag else t.location_name(loc.title)
        kb.button(text=label, callback_data=Shop(step="loc", loc=loc.id))
    kb.adjust(2)
    kb.row(InlineKeyboardButton(text=t("btn_back"), callback_data=Shop(step="exit").pack()))
    return kb.as_markup()


def categories_kb(
    t: Texts,
    items: Sequence[Category],
    loc: int,
    other: bool,
    custom: bool = False,
    back_cb: str | None = None,
    direct_of: int = 0,
) -> InlineKeyboardMarkup:
    """Categories, or one category's subcategories; `direct_of` adds the plans right in that
    category under "other plans"."""
    kb = InlineKeyboardBuilder()
    for cat in items:
        kb.button(text=cat.title, callback_data=Shop(step="cat", loc=loc, cat=cat.id))
    if other:
        kb.button(text=t("btn_other_plans"), callback_data=Shop(step="cat", loc=loc, cat=0))
    if direct_of:
        kb.button(
            text=t("btn_other_plans"), callback_data=Shop(step="cat", loc=loc, cat=direct_of, kind="direct")
        )
    kb.adjust(2)
    if custom:
        kb.row(InlineKeyboardButton(text=t("btn_custom_plan"), callback_data=Shop(step="custom").pack()))
    kb.row(InlineKeyboardButton(text=t("btn_back"), callback_data=back_cb or Shop(step="exit").pack()))
    return kb.as_markup()


def plan_title(t: Texts, plan: Plan) -> str:
    """Plan name with its own emoji and badge (CAT-02)."""
    style = plan.button_style if isinstance(plan.button_style, dict) else {}
    title = plan.title
    if style.get("emoji"):
        title = f"{style['emoji']} {title}"
    if style.get("badge"):
        title = f"{title} {t('badge_' + str(style['badge']))}"
    return title


def plans_kb(
    t: Texts,
    items: Sequence[tuple[Plan, int]],
    *,
    back_cb: str,
    svc: int = 0,
    kind: str = "",
    custom: bool = False,
) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    for plan, price in items:
        style = plan.button_style if isinstance(plan.button_style, dict) else {}
        extra: dict[str, Any] = {}
        if style.get("style") in {"primary", "success", "danger"}:
            extra["style"] = style["style"]
        if style.get("emoji_id"):
            extra["icon_custom_emoji_id"] = str(style["emoji_id"])
        kb.row(
            InlineKeyboardButton(
                text=t("plan_button", title=plan_title(t, plan), price=money(price)),
                callback_data=Shop(step="plan", plan=plan.id, svc=svc, kind=kind).pack(),
                **extra,
            )
        )
    if custom:
        kb.row(InlineKeyboardButton(text=t("btn_custom_plan"), callback_data=Shop(step="custom").pack()))
    kb.row(InlineKeyboardButton(text=t("btn_back"), callback_data=back_cb))
    return kb.as_markup()


def durations_kb(
    t: Texts, days: Sequence[int], *, loc: int, cat: int, every: bool, back_cb: str, custom: bool = False
) -> InlineKeyboardMarkup:
    """Buying by duration first (Foxima parity): one button per plan length."""
    kb = InlineKeyboardBuilder()
    for value in days:
        kb.button(
            text=t("duration_option", days=value) if value > 0 else t("duration_unlimited"),
            callback_data=Shop(step="dur", loc=loc, cat=cat, n=value, kind="all" if every else ""),
        )
    kb.adjust(2)
    if custom:
        kb.row(InlineKeyboardButton(text=t("btn_custom_plan"), callback_data=Shop(step="custom").pack()))
    kb.row(InlineKeyboardButton(text=t("btn_back"), callback_data=back_cb))
    return kb.as_markup()


def checkout_kb(
    t: Texts, *, order_id: int, can_wallet: bool, methods: Sequence[str], discount: bool, bulk_plan: int = 0
) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    if can_wallet:
        kb.row(
            InlineKeyboardButton(
                text=t("btn_pay_wallet"), callback_data=Pay(method="wallet", order=order_id).pack()
            )
        )
    for method in methods:
        kb.row(
            InlineKeyboardButton(
                text=t(f"btn_pay_{method}"), callback_data=Pay(method=method, order=order_id).pack()
            )
        )
    if discount:
        kb.row(InlineKeyboardButton(text=t("btn_discount"), callback_data=Shop(step="discount").pack()))
    if bulk_plan:
        kb.row(
            InlineKeyboardButton(
                text=t("btn_bulk_buy"), callback_data=Shop(step="bulk", plan=bulk_plan).pack()
            )
        )
    kb.row(InlineKeyboardButton(text=t("btn_cancel"), callback_data=Shop(step="cancel").pack()))
    return kb.as_markup()


def topup_methods_kb(t: Texts, amount: int, methods: Sequence[str]) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    for method in methods:
        kb.row(
            InlineKeyboardButton(
                text=t(f"btn_pay_{method}"), callback_data=Pay(method=method, amount=amount).pack()
            )
        )
    kb.row(InlineKeyboardButton(text=t("btn_back"), callback_data=Wallet(action="home").pack()))
    return kb.as_markup()


def wallet_kb(t: Texts, *, transfer: bool = False) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    kb.button(text=t("btn_topup"), callback_data=Wallet(action="topup"))
    kb.button(text=t("btn_history"), callback_data=Wallet(action="history"))
    kb.button(text=t("btn_redeem_gift"), callback_data=Wallet(action="gift"))
    if transfer:
        kb.button(text=t("btn_transfer"), callback_data=Wallet(action="transfer"))
    kb.button(text=t("btn_my_codes"), callback_data=Wallet(action="codes"))
    kb.button(text=t("btn_my_orders"), callback_data=Wallet(action="orders"))
    kb.adjust(2, 2, 1, 1)  # our rows as they were; «my orders» on its own row below
    return kb.as_markup()


def amounts_kb(t: Texts, presets: Sequence[int]) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    for amount in presets:
        kb.button(
            text=t("amount_button", amount=money(amount)),
            callback_data=Wallet(action="amount", amount=amount),
        )
    kb.button(text=t("btn_custom_amount"), callback_data=Wallet(action="custom"))
    kb.adjust(2)
    kb.row(InlineKeyboardButton(text=t("btn_back"), callback_data=Wallet(action="home").pack()))
    return kb.as_markup()


def history_kb(t: Texts, before: int | None) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    if before:
        kb.button(text=t("btn_more"), callback_data=Wallet(action="history", before=before))
    kb.button(text=t("btn_back"), callback_data=Wallet(action="home"))
    kb.adjust(1)
    return kb.as_markup()


def guides_kb(t: Texts, items: Sequence[dict[str, Any]]) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    for index, item in enumerate(items[:12]):
        kb.button(text=str(item.get("title") or "")[:40], callback_data=Svc(action="guide", id=index))
    kb.adjust(2)
    return kb.as_markup()


def services_kb(
    t: Texts,
    items: Sequence[Service],
    page: int,
    has_next: bool,
    *,
    prefs: dict[str, int] | None = None,
    stock: bool = False,
    muted: bool | None = None,
    all_links: bool = False,
    claim: bool = False,
    guides: bool = False,
    claim_first: bool = False,
) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    if claim and claim_first:
        kb.row(InlineKeyboardButton(text=t("btn_import_service"), callback_data=Svc(action="claim").pack()))
    if all_links:
        kb.row(InlineKeyboardButton(text=t("btn_all_links"), callback_data=Svc(action="all").pack()))
    from paurubot.core.formatting import size

    options = prefs or {"name": 1, "columns": 1}
    buttons = []
    for service in items:
        parts = [STATUS_ICON.get(service.status, "")]
        if options.get("prefix"):
            parts.append(t("layout_prefix"))
        if options.get("name"):
            parts.append(service.label or service.panel_username)
        else:
            parts.append(f"#{service.id}")
        if options.get("panel") and service.panel:
            parts.append(service.panel.name)
        if options.get("volume"):
            parts.append(size(service.remaining_bytes) if service.data_limit else "∞")
        buttons.append(
            InlineKeyboardButton(text=" ".join(parts), callback_data=Svc(action="view", id=service.id).pack())
        )
    if buttons:
        kb.row(*buttons, width=options["columns"])
    kb.row(InlineKeyboardButton(text=t("layout_title"), callback_data=Svc(action="layout").pack()))
    nav: list[InlineKeyboardButton] = []
    if page > 0:
        nav.append(
            InlineKeyboardButton(text=t("btn_prev"), callback_data=Svc(action="list", page=page - 1).pack())
        )
    if has_next:
        nav.append(
            InlineKeyboardButton(text=t("btn_next"), callback_data=Svc(action="list", page=page + 1).pack())
        )
    if nav:
        kb.row(*nav)
    if stock:
        kb.row(InlineKeyboardButton(text=t("btn_stock"), callback_data=Svc(action="stock").pack()))
    if claim and not claim_first:
        kb.row(InlineKeyboardButton(text=t("btn_import_service"), callback_data=Svc(action="claim").pack()))
    if guides:
        kb.row(InlineKeyboardButton(text=t("btn_guides"), callback_data=Svc(action="guides").pack()))
    kb.row(InlineKeyboardButton(text=t("btn_lookup"), callback_data=Svc(action="lookup").pack()))
    if muted is not None:
        kb.row(
            InlineKeyboardButton(
                text=t("btn_alerts_on") if muted else t("btn_alerts_off"),
                callback_data=Svc(action="mute").pack(),
            )
        )
    return kb.as_markup()


def back_to_services(t: Texts) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    kb.row(InlineKeyboardButton(text=t("btn_back"), callback_data=Svc(action="list").pack()))
    return kb.as_markup()


def service_kb(
    t: Texts,
    service: Service,
    *,
    extras: tuple[int | None, int | None],
    upgrade: bool,
    move: bool = False,
    card: bool = False,
    cancel: bool = False,
    link: str | None = None,
    auto: bool | None = None,
) -> InlineKeyboardMarkup:
    from paurubot.core.orders import can_change

    sid = service.id
    kb = InlineKeyboardBuilder()
    kb.button(text=t("btn_refresh"), callback_data=Svc(action="view", id=sid))
    kb.button(text=t("btn_links"), callback_data=Svc(action="links", id=sid))
    kb.button(text=t("btn_qr"), callback_data=Svc(action="qr", id=sid))
    if card:
        kb.button(text=t("btn_infocard"), callback_data=Svc(action="card", id=sid))
    if (
        not service.is_trial
        and can_change(service, "renew")
        and (service.panel is None or (service.panel.options or {}).get("allow_renewals") is not False)
    ):
        kb.button(text=t("btn_renew"), callback_data=Svc(action="renew", id=sid))
    if not service.is_trial:
        if extras[0] is not None:
            kb.button(text=t("btn_extra_volume"), callback_data=Svc(action="extra_gb", id=sid))
        if extras[1] is not None:
            kb.button(text=t("btn_extra_days"), callback_data=Svc(action="extra_days", id=sid))
    if auto is not None:
        kb.button(
            text=t("btn_auto_renew_on") if auto else t("btn_auto_renew_off"),
            callback_data=Svc(action="auto", id=sid),
        )
    if upgrade and can_change(service, "upgrade"):
        kb.button(text=t("btn_upgrade"), callback_data=Svc(action="upgrade", id=sid))
    if move and not service.is_trial:
        kb.button(text=t("btn_move"), callback_data=Svc(action="move", id=sid))
    if can_change(service, "revoke"):
        kb.button(text=t("btn_revoke"), callback_data=Svc(action="revoke", id=sid))
    kb.button(
        text=t("volume_unmute" if service.volume_muted else "volume_mute"),
        callback_data=Svc(action="volume_alert", id=sid, value=int(not service.volume_muted)),
    )
    kb.button(text=t("btn_rename"), callback_data=Svc(action="rename", id=sid))
    kb.button(text=t("btn_report_problem"), callback_data=Svc(action="report", id=sid))
    from paurubot.bot.routers.foxima import FoximaCb

    kb.button(text=t("outage_details"), callback_data=FoximaCb(action="dispute", id=sid))
    if cancel and not service.is_trial:
        kb.button(text=t("btn_cancel_service"), callback_data=Svc(action="cancel", id=sid))
    kb.adjust(2)
    if link:
        from aiogram.types import CopyTextButton

        kb.row(InlineKeyboardButton(text=t("btn_copy_link"), copy_text=CopyTextButton(text=link[:256])))
    kb.row(InlineKeyboardButton(text=t("btn_back"), callback_data=Svc(action="list").pack()))
    return kb.as_markup()


def auto_renew_kb(
    t: Texts,
    service_id: int,
    plans: Sequence[tuple[Plan, int]],
    *,
    gb_options: Sequence[int],
    day_options: Sequence[int],
    chosen: dict[str, Any] | None,
    removable: bool = False,
) -> InlineKeyboardMarkup:
    """Choosing what auto-renewal buys (F-02); the current choice carries a check mark."""
    chosen = chosen or {}
    mode = chosen.get("mode")

    def mark(on: bool, text: str) -> str:
        return f"✅ {text}" if on else text

    kb = InlineKeyboardBuilder()
    for plan, price in plans:
        on = mode == "renew" and chosen.get("plan_id") == plan.id
        kb.row(
            InlineKeyboardButton(
                text=mark(on, t("auto_renew_plan_option", plan=plan.title, price=money(price))),
                callback_data=Svc(action="auto_plan", id=service_id, value=plan.id).pack(),
            )
        )
    for kind, options, action in (("gb", gb_options, "auto_gb"), ("days", day_options, "auto_days")):
        if not options:
            continue
        current = chosen.get(kind) if mode == "extra" else None
        kb.row(
            *[
                InlineKeyboardButton(
                    text=mark(current == value, t(f"auto_renew_{kind}_option", value=value)),
                    callback_data=Svc(
                        action=action, id=service_id, value=0 if current == value else value
                    ).pack(),
                )
                for value in options
            ]
        )
    if mode or removable:
        kb.row(
            InlineKeyboardButton(
                text=t("btn_auto_renew_disable"), callback_data=Svc(action="auto_off", id=service_id).pack()
            )
        )
    kb.row(InlineKeyboardButton(text=t("btn_back"), callback_data=Svc(action="view", id=service_id).pack()))
    return kb.as_markup()


def extra_kb(
    t: Texts,
    service_id: int,
    kind: str,
    options: Sequence[int],
    unit_price: int,
    packages: Sequence[tuple[int, dict[str, Any]]] = (),
) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    # Ready-made packages first (ClockBot parity), each its own row; then the per-unit amounts.
    for index, pack in packages:
        kb.row(
            InlineKeyboardButton(
                text=t(f"extra_{kind}_package", value=pack["amount"], price=money(int(pack["price"]))),
                callback_data=Svc(action=f"pack_{kind}", id=service_id, value=index).pack(),
            )
        )
    for value in options:
        kb.button(
            text=t(f"extra_{kind}_option", value=value, price=money(value * unit_price)),
            callback_data=Svc(action=f"buy_{kind}", id=service_id, value=value),
        )
    kb.adjust(2)
    kb.row(InlineKeyboardButton(text=t("btn_back"), callback_data=Svc(action="view", id=service_id).pack()))
    return kb.as_markup()


def move_kb(t: Texts, service_id: int, targets: Sequence[Any]) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    for location in targets:
        title = (
            f"{location.flag} {t.location_name(location.title)}"
            if location.flag
            else t.location_name(location.title)
        )
        kb.button(text=title, callback_data=Svc(action="move_to", id=service_id, value=location.id))
    kb.adjust(2)
    kb.row(InlineKeyboardButton(text=t("btn_back"), callback_data=Svc(action="view", id=service_id).pack()))
    return kb.as_markup()


def confirm(t: Texts, yes: str, no: str) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    kb.button(text=t("btn_yes"), callback_data=yes)
    kb.button(text=t("btn_no"), callback_data=no)
    return kb.as_markup()


def _ticket_open_button(
    t: Texts, label_key: str, *, miniapp_url: str | None = None, action: str = "new"
) -> InlineKeyboardButton:
    if miniapp_url:
        from aiogram.types import WebAppInfo

        return InlineKeyboardButton(text=t(label_key), web_app=WebAppInfo(url=miniapp_url))
    return InlineKeyboardButton(text=t(label_key), callback_data=Ticket(action=action).pack())


def tickets_kb(
    t: Texts,
    items: Sequence[Any],
    *,
    has_faq: bool = False,
    intake: bool = True,
    miniapp_url: str | None = None,
) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    if not miniapp_url:
        for ticket in items:
            kb.row(
                InlineKeyboardButton(
                    text=t(
                        "ticket_button",
                        id=ticket.id,
                        subject=ticket.subject,
                        status=t(f"ticket_status_{ticket.status.value}"),
                    ),
                    callback_data=Ticket(action="view", id=ticket.id).pack(),
                )
            )
    if has_faq:
        kb.row(InlineKeyboardButton(text=t("btn_support_faq"), callback_data=Ticket(action="faq").pack()))
    if not intake and not miniapp_url:
        return kb.as_markup()
    kb.row(
        _ticket_open_button(
            t,
            "btn_tickets_miniapp" if miniapp_url else "btn_new_ticket",
            miniapp_url=miniapp_url,
            action="new",
        )
    )
    return kb.as_markup()


def support_faq_kb(
    t: Texts, items: Sequence[dict[str, Any]], *, miniapp_url: str | None = None
) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    for idx, item in enumerate(items):
        kb.row(
            InlineKeyboardButton(
                text=str(item.get("q") or "")[:60],
                callback_data=Ticket(action="faq_item", id=idx).pack(),
            )
        )
    kb.row(
        _ticket_open_button(
            t,
            "btn_tickets_miniapp" if miniapp_url else "btn_ticket_continue",
            miniapp_url=miniapp_url,
            action="new_direct",
        )
    )
    kb.row(InlineKeyboardButton(text=t("btn_back"), callback_data=Ticket(action="list").pack()))
    return kb.as_markup()


def departments_kb(t: Texts, items: Sequence[Any]) -> InlineKeyboardMarkup:
    """Which desk a new ticket is for (F-14)."""
    kb = InlineKeyboardBuilder()
    for desk in items:
        kb.button(text=desk.title, callback_data=Ticket(action="dept", id=desk.id))
    kb.adjust(2)
    kb.row(InlineKeyboardButton(text=t("btn_back"), callback_data=Ticket(action="list").pack()))
    return kb.as_markup()


def ticket_kb(t: Texts, ticket_id: int, closed: bool, *, can_reopen: bool = False) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    if not closed or can_reopen:
        kb.button(text=t("btn_ticket_reply"), callback_data=Ticket(action="reply", id=ticket_id))
    if not closed:
        kb.button(text=t("btn_ticket_close"), callback_data=Ticket(action="close", id=ticket_id))
    kb.button(text=t("btn_back"), callback_data=Ticket(action="list"))
    kb.adjust(2)
    return kb.as_markup()


def copy_kb(items: Sequence[tuple[str, str]]) -> InlineKeyboardMarkup | None:
    """One-tap copy buttons (Bot API copy_text): (label, value) pairs, empty values skipped."""
    from aiogram.types import CopyTextButton

    rows = [
        [InlineKeyboardButton(text=label[:64], copy_text=CopyTextButton(text=str(value)[:256]))]
        for label, value in items
        if value
    ]
    return InlineKeyboardMarkup(inline_keyboard=rows) if rows else None
