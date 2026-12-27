"""Render the shop's customer account layout and owned checkout links."""

from typing import Any

from aiogram.types import InlineKeyboardButton, InlineKeyboardMarkup, WebAppInfo
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.bot.callbacks import Menu, Nav, Ticket, Wallet
from paurubot.config import get_settings
from paurubot.core.formatting import money
from paurubot.db.base import utcnow
from paurubot.db.models import Customer, Payment, PaymentStatus
from paurubot.foxima.ux import normalize_account_layout
from paurubot.i18n import Texts
from paurubot.payments.chains import NETWORKS

LABELS = {
    "topup": "btn_topup",
    "transactions": "btn_history",
    "gift_code": "btn_redeem_gift",
    "wallet_transfer": "btn_transfer",
    "codes": "btn_my_codes",
    "orders": "btn_my_orders",
    "pending_payments": "fx_acct_pending_payments",
    "crypto_review": "acct_crypto_review",
    "phone_verify": "fx_acct_phone_verify",
    "tickets": "btn_tickets",
    "referrals": "btn_referral",
    "wheel": "btn_wheel",
    "back": "btn_back",
}


def _base(cfg: dict[str, Any]) -> str:
    url = get_settings().public_url.rstrip("/")
    return url if cfg.get("miniapp_enabled", True) and url.startswith("https://") else ""


def _pending(customer: Customer, crypto: bool) -> list[Any]:
    return [
        Payment.shop_id == customer.shop_id,
        Payment.customer_id == customer.id,
        Payment.provider.in_(list(NETWORKS)) if crypto else Payment.provider.not_in(list(NETWORKS)),
        (Payment.status == PaymentStatus.VERIFYING)
        | (
            (Payment.status == PaymentStatus.PENDING)
            & (Payment.expires_at.is_(None) | (Payment.expires_at > utcnow()))
        ),
    ]


async def account_keyboard(
    session: AsyncSession, customer: Customer, t: Texts, cfg: dict[str, Any]
) -> InlineKeyboardMarkup:
    from paurubot.bot.routers.start import item_shown

    controls = {
        key: Wallet(action=action).pack()
        for key, action in {
            "topup": "topup",
            "transactions": "history",
            "gift_code": "gift",
            "codes": "codes",
            "orders": "orders",
        }.items()
    }
    controls["tickets"] = Ticket(action="list").pack()
    controls["back"] = Nav(to="home").pack()
    if cfg.get("wallet_transfer_enabled"):
        controls["wallet_transfer"] = Wallet(action="transfer").pack()
    if not customer.phone:
        controls["phone_verify"] = Wallet(action="phone_verify").pack()
    for key, item in (("referrals", "referral"), ("wheel", "wheel")):
        if item_shown(item, cfg):
            controls[key] = Menu(item=item).pack()
    layout = normalize_account_layout(cfg.get("account_keyboard_layout"))
    rows = []
    for row in layout:
        buttons = []
        for cell in row:
            key = cell["id"]
            if key in {"pending_payments", "crypto_review"} and _base(cfg):
                crypto = key == "crypto_review"
                if (not crypto or cfg.get("crypto_enabled")) and await session.scalar(
                    select(Payment.id).where(*_pending(customer, crypto)).limit(1)
                ):
                    controls[key] = Wallet(action=key).pack()
            if key in controls:
                buttons.append(
                    InlineKeyboardButton(
                        text=t(LABELS[key]),
                        callback_data=controls[key],
                        style=cell["style"] if cell["style"] != "none" else None,
                    )
                )
        if buttons:
            rows.append(buttons)
    return InlineKeyboardMarkup(inline_keyboard=rows)


async def payment_keyboard(
    session: AsyncSession, customer: Customer, t: Texts, cfg: dict[str, Any], action: str, before: int
) -> InlineKeyboardMarkup | None:
    crypto = action == "crypto_review"
    base = _base(cfg)
    if not base or (crypto and not cfg.get("crypto_enabled")):
        return None
    stmt = select(Payment.id, Payment.amount, Payment.provider).where(*_pending(customer, crypto))
    if before > 0:
        stmt = stmt.where(Payment.id < before)
    payments = (await session.execute(stmt.order_by(Payment.id.desc()).limit(9))).all()
    if not payments:
        return None
    rows = [
        [
            InlineKeyboardButton(
                text=f"#{p.id} · {p.provider} · {money(p.amount)}",
                web_app=WebAppInfo(url=f"{base}/app/payment/{p.id}"),
            )
        ]
        for p in payments[:8]
    ]
    if len(payments) > 8:
        rows.append(
            [
                InlineKeyboardButton(
                    text=t("btn_more"), callback_data=Wallet(action=action, before=payments[7].id).pack()
                )
            ]
        )
    rows.append([InlineKeyboardButton(text=t("btn_back"), callback_data=Wallet(action="home").pack())])
    return InlineKeyboardMarkup(inline_keyboard=rows)
