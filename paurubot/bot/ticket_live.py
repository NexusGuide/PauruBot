"""Telegram ticket rendering and short-lived private chat views."""

import html
import re

from aiogram.exceptions import TelegramAPIError, TelegramBadRequest
from aiogram.types import CallbackQuery, InlineKeyboardMarkup, Message
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot import kv
from paurubot.core import settings
from paurubot.db.models import Ticket, TicketStatus
from paurubot.i18n import Texts


def transcript(lines: list[str], limit: int = 3900) -> str:
    # Drop whole earlier messages first, keeping markup and escaped entities intact.
    text = "\n\n".join(lines)
    if len(text) <= limit:
        return text
    kept = []
    used = 0
    for line in reversed(lines):
        if used + len(line) + 2 > limit:
            break
        kept.append(line)
        used += len(line) + 2
    if kept:
        return "…\n" + "\n\n".join(reversed(kept))
    plain = html.unescape(re.sub(r"<[^>]+>", "", lines[-1]))
    tail = []
    size = 1
    for char in reversed(plain):
        safe = html.escape(char, quote=False)
        if size + len(safe) > limit:
            break
        tail.append(safe)
        size += len(safe)
    return "…" + "".join(reversed(tail))


def key(shop: int, chat: int) -> str:
    return f"ticket_view:{shop}:{chat}"


async def leave(shop: int, chat: int) -> None:
    try:
        await kv.unmark(key(shop, chat))
    except Exception:
        return


async def active(shop: int, chat: int, bot: int, tid: int, role: str) -> int | None:
    k = key(shop, chat)
    try:
        raw = (await kv.marked([k])).get(k, "")
        prefix = f"{bot}:{role}:{tid}:"
        if raw.startswith(prefix):
            return int(raw[len(prefix) :])
    except Exception:
        return None
    return None


async def display(
    db: AsyncSession,
    call: CallbackQuery,
    ticket: Ticket,
    role: str,
    text: str,
    kb: InlineKeyboardMarkup,
    *,
    rich_options: dict[str, object] | None = None,
) -> None:
    from paurubot.bot.utils import show

    seconds = int(await settings.get(db, ticket.shop_id, "ticket_live_seconds") or 0)
    msg = call.message
    if (
        not seconds
        or ticket.status == TicketStatus.CLOSED
        or not isinstance(msg, Message)
        or msg.chat.type != "private"
        or msg.chat.id != call.from_user.id
        or not call.bot
    ):
        await show(call, text, kb, rich_options=rich_options or {})
        return
    mid = msg.message_id
    sent = False
    if msg.text is not None:
        try:
            await msg.edit_text(text, reply_markup=kb, disable_web_page_preview=True)
            sent = True
        except TelegramBadRequest as exc:
            sent = "not modified" in str(exc)
    if not sent:
        fresh = await msg.answer(text, reply_markup=kb, disable_web_page_preview=True)
        mid = fresh.message_id
    try:
        await kv.mark(key(ticket.shop_id, msg.chat.id), seconds, f"{call.bot.id}:{role}:{ticket.id}:{mid}")
    except Exception:
        return


async def refresh_staff(db: AsyncSession, ticket: Ticket, chat: int, t: Texts) -> bool:
    from paurubot.bot.context import resolve_staff
    from paurubot.bot.routers.admin import _ticket_view
    from paurubot.notifications import telegram

    if ticket.status == TicketStatus.CLOSED or chat <= 0:
        return False
    bot = await telegram.bot_for(ticket.shop_id)
    if not bot:
        return False
    mid = await active(ticket.shop_id, chat, bot.id, ticket.id, "staff")
    if not mid:
        return False
    staff = await resolve_staff(db, ticket.shop_id, chat)
    if not staff or not staff.can("tickets.reply"):
        return False
    text, kb = await _ticket_view(db, t, ticket, staff)
    if await active(ticket.shop_id, chat, bot.id, ticket.id, "staff") != mid:
        return False
    try:
        await bot.edit_message_text(
            chat_id=chat, message_id=mid, text=text, reply_markup=kb, disable_web_page_preview=True
        )
        return True
    except TelegramBadRequest as exc:
        return "not modified" in str(exc)
    except TelegramAPIError:
        return False


async def customer_active(ticket: Ticket, chat: int) -> bool:
    from paurubot.notifications import telegram

    if chat <= 0 or ticket.status == TicketStatus.CLOSED:
        return False
    bot = await telegram.bot_for(ticket.shop_id)
    return bool(bot and await active(ticket.shop_id, chat, bot.id, ticket.id, "customer"))


def preview(caption: str, body: str, limit: int = 3900) -> str:
    room = limit - len(caption) - 3
    if not body or room < 1:
        return caption
    parts = []
    for ch in body:
        escaped = html.escape(ch, quote=False)
        if len(escaped) > room:
            parts.append("…")
            break
        parts.append(escaped)
        room -= len(escaped)
    return caption + "\n\n" + "".join(parts)
