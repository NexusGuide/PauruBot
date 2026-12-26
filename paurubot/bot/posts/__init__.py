"""Private staff commands for active trust channels."""

from __future__ import annotations

from dataclasses import dataclass
from importlib import import_module
from importlib.util import find_spec
from types import ModuleType
from typing import Any
from urllib.parse import urlsplit

from aiogram import Bot, F, Router
from aiogram.exceptions import TelegramAPIError
from aiogram.filters import Command, CommandObject
from aiogram.types import ChatMemberUpdated, InlineKeyboardButton, InlineKeyboardMarkup, Message
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.audit.log import Actor, record
from paurubot.bot.context import StaffIdentity
from paurubot.bot.utils import StaffOnly
from paurubot.db.models import AuditLog, Shop, TrustChannel
from paurubot.i18n import Texts

router = Router(name="channel_posts")


def extensions() -> dict[str, ModuleType]:
    # A fixed list lets each action be installed independently.
    modules = {}
    for name in (
        "send",
        "buttons",
        "edit",
        "delete",
        "pin",
        "draft",
        "schedule",
        "expire",
        "agenda",
        "track",
    ):
        path = f"{__name__}.{name}"
        if find_spec(path) is not None:
            modules[name] = import_module(path)
    return modules


def number(value: str) -> int:
    if not value.isdecimal() or not 0 < int(value) < 2**31:
        raise ValueError
    return int(value)


def split_buttons(text: str) -> tuple[str, list[tuple[str, str]]]:
    body = []
    buttons: list[tuple[str, str]] = []
    for line in text.splitlines():
        if not line.startswith("+ "):
            body.append(line)
            continue
        label, _, link = line[2:].partition("|")
        label, link = label.strip(), link.strip()
        parsed = urlsplit(link)
        if (
            not 1 <= len(label) <= 64
            or parsed.scheme != "https"
            or not parsed.hostname
            or parsed.username is not None
            or any(c.isspace() for c in link)
            or len(link) > 1024
            or len(buttons) >= 8
        ):
            raise ValueError
        buttons.append((label, link))
    return "\n".join(body).strip(), buttons


def markup(buttons: list[tuple[str, str]]) -> InlineKeyboardMarkup | None:
    return (
        InlineKeyboardMarkup(inline_keyboard=[[InlineKeyboardButton(text=t, url=u)] for t, u in buttons])
        if buttons
        else None
    )


def content(text: str, reply: Message | None) -> dict[str, Any]:
    body, buttons = split_buttons(text)
    kind, file_id = "text", None
    if reply:
        if reply.photo:
            kind, file_id = "photo", reply.photo[-1].file_id
        elif reply.video:
            kind, file_id = "video", reply.video.file_id
        elif reply.document:
            kind, file_id = "document", reply.document.file_id
        if not body:
            body = (reply.caption or reply.text or "").strip()
    if (not body and not file_id) or len(body) > (1024 if file_id else 4096):
        raise ValueError
    return {"text": body, "buttons": buttons, "media": kind, "file": file_id}


async def publish(bot: Bot, chat: int, data: dict[str, Any]) -> int:
    keyboard = markup(data["buttons"])
    if data["media"] == "text":
        sent = await bot.send_message(chat, data["text"], parse_mode=None, reply_markup=keyboard)
    else:
        caption = data["text"] or None
        if data["media"] == "photo":
            sent = await bot.send_photo(
                chat, data["file"], caption=caption, parse_mode=None, reply_markup=keyboard
            )
        elif data["media"] == "video":
            sent = await bot.send_video(
                chat, data["file"], caption=caption, parse_mode=None, reply_markup=keyboard
            )
        elif data["media"] == "document":
            sent = await bot.send_document(
                chat, data["file"], caption=caption, parse_mode=None, reply_markup=keyboard
            )
        else:
            raise KeyError(data["media"])
    return sent.message_id


async def check_access(bot: Bot, chat: int, user: int, right: str) -> None:
    if (await bot.get_chat(chat)).type != "channel":
        raise PermissionError
    for uid in (bot.id, user):
        member = await bot.get_chat_member(chat, uid)
        if member.status == "creator":
            continue
        if member.status != "administrator" or not getattr(member, right, False):
            raise PermissionError


@dataclass
class Post:
    db: AsyncSession
    bot: Bot
    shop: int
    channel: TrustChannel
    user: int
    message: Message
    fa: bool

    def tr(self, fa: str, en: str) -> str:
        return fa if self.fa else en

    @property
    def chat(self) -> int:
        return self.channel.chat_id


@router.message(
    Command("post"), F.chat.type == "private", StaffOnly("broadcast.send"), StaffOnly("settings.write")
)
async def handle(
    message: Message,
    command: CommandObject,
    session: AsyncSession,
    shop: Shop,
    staff: StaffIdentity,
    t: Texts,
    bot: Bot,
) -> None:
    if not message.from_user:
        return
    fa = t.locale == "fa"
    actions = extensions()
    parts = (command.args or "").split(maxsplit=2)
    if not parts:
        channels = await session.scalars(
            select(TrustChannel)
            .where(TrustChannel.shop_id == shop.id, TrustChannel.is_active.is_(True))
            .order_by(TrustChannel.id)
        )
        lines = [t("post_common_active_trust_channels")]
        lines.extend(f"{c.id} · {c.title or c.chat_id}" for c in channels)
        lines.append(t("post_common_replace_id_with_the_channel_number_a"))
        for key, module in actions.items():
            lines.append(f"/post ID {key} " + module.HELP[0 if fa else 1])
        lines.append(t("post_common_one_button_per_line"))
        lines.append("+ label | https://example.org")
        page = ""
        for line in lines:
            if len(page) + len(line) > 3800:
                await message.answer(page, parse_mode=None)
                page = ""
            page += line + "\n"
        await message.answer(page, parse_mode=None)
        return
    try:
        if len(parts) < 2 or parts[1] not in actions:
            raise ValueError
        channel = await session.scalar(
            select(TrustChannel).where(
                TrustChannel.shop_id == shop.id,
                TrustChannel.id == number(parts[0]),
                TrustChannel.is_active.is_(True),
            )
        )
        if not channel:
            raise PermissionError
        action = actions[parts[1]]
        ctx = Post(session, bot, shop.id, channel, message.from_user.id, message, fa)
        await check_access(bot, ctx.chat, ctx.user, action.RIGHT)
        result = await action.run(ctx, parts[2] if len(parts) > 2 else "")
        await record(
            session,
            shop_id=shop.id,
            actor=Actor("staff", staff.id),
            action="channel." + parts[1],
            entity="trust_channel",
            entity_id=channel.id,
            after={"operator": ctx.user, "request": message.message_id},
        )
        await session.commit()
    except ValueError:
        result = t("post_common_invalid_input_see_post")
    except PermissionError:
        result = t("post_common_inactive_channel_or_insufficient_per")
    except TelegramAPIError:
        result = t("post_common_unconfirmed_check_the_channel_before")
    await message.answer(result, parse_mode=None)
"""Private staff commands for active trust channels."""

from __future__ import annotations

from dataclasses import dataclass
from importlib import import_module
from importlib.util import find_spec
from types import ModuleType
from typing import Any
from urllib.parse import urlsplit

from aiogram import Bot, F, Router
from aiogram.exceptions import TelegramAPIError
from aiogram.filters import Command, CommandObject
from aiogram.types import InlineKeyboardButton, InlineKeyboardMarkup, Message
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.audit.log import Actor, record
from paurubot.bot.context import StaffIdentity
from paurubot.bot.utils import StaffOnly
from paurubot.db.models import Shop, TrustChannel
from paurubot.i18n import Texts

router = Router(name="channel_posts")


def extensions() -> dict[str, ModuleType]:
    # A fixed list lets each action be installed independently.
    modules = {}
    for name in (
        "send",
        "buttons",
        "edit",
        "delete",
        "pin",
        "draft",
        "schedule",
        "expire",
        "agenda",
        "track",
        "auto",
        "members",
    ):
        path = f"{__name__}.{name}"
        if find_spec(path) is not None:
            modules[name] = import_module(path)
    return modules


def number(value: str) -> int:
    if not value.isdecimal() or not 0 < int(value) < 2**31:
        raise ValueError
    return int(value)


def split_buttons(text: str) -> tuple[str, list[tuple[str, str]]]:
    body = []
    buttons: list[tuple[str, str]] = []
    for line in text.splitlines():
        if not line.startswith("+ "):
            body.append(line)
            continue
        label, _, link = line[2:].partition("|")
        label, link = label.strip(), link.strip()
        parsed = urlsplit(link)
        if (
            not 1 <= len(label) <= 64
            or parsed.scheme != "https"
            or not parsed.hostname
            or parsed.username is not None
            or any(c.isspace() for c in link)
            or len(link) > 1024
            or len(buttons) >= 8
        ):
            raise ValueError
        buttons.append((label, link))
    return "\n".join(body).strip(), buttons


def markup(buttons: list[tuple[str, str]]) -> InlineKeyboardMarkup | None:
    return (
        InlineKeyboardMarkup(inline_keyboard=[[InlineKeyboardButton(text=t, url=u)] for t, u in buttons])
        if buttons
        else None
    )


def content(text: str, reply: Message | None) -> dict[str, Any]:
    body, buttons = split_buttons(text)
    kind, file_id = "text", None
    if reply:
        if reply.photo:
            kind, file_id = "photo", reply.photo[-1].file_id
        elif reply.video:
            kind, file_id = "video", reply.video.file_id
        elif reply.document:
            kind, file_id = "document", reply.document.file_id
        if not body:
            body = (reply.caption or reply.text or "").strip()
    if (not body and not file_id) or len(body) > (1024 if file_id else 4096):
        raise ValueError
    return {"text": body, "buttons": buttons, "media": kind, "file": file_id}


async def publish(bot: Bot, chat: int, data: dict[str, Any]) -> int:
    keyboard = markup(data["buttons"])
    if data["media"] == "text":
        sent = await bot.send_message(chat, data["text"], parse_mode=None, reply_markup=keyboard)
    else:
        caption = data["text"] or None
        if data["media"] == "photo":
            sent = await bot.send_photo(
                chat, data["file"], caption=caption, parse_mode=None, reply_markup=keyboard
            )
        elif data["media"] == "video":
            sent = await bot.send_video(
                chat, data["file"], caption=caption, parse_mode=None, reply_markup=keyboard
            )
        elif data["media"] == "document":
            sent = await bot.send_document(
                chat, data["file"], caption=caption, parse_mode=None, reply_markup=keyboard
            )
        else:
            raise KeyError(data["media"])
    return sent.message_id


async def check_access(bot: Bot, chat: int, user: int, right: str) -> None:
    if (await bot.get_chat(chat)).type != "channel":
        raise PermissionError
    for uid in (bot.id, user):
        member = await bot.get_chat_member(chat, uid)
        if member.status == "creator":
            continue
        if member.status != "administrator" or not getattr(member, right, False):
            raise PermissionError


@dataclass
class Post:
    db: AsyncSession
    bot: Bot
    shop: int
    channel: TrustChannel
    user: int
    message: Message
    fa: bool

    def tr(self, fa: str, en: str) -> str:
        return fa if self.fa else en

    @property
    def chat(self) -> int:
        return self.channel.chat_id


@router.message(
    Command("post"), F.chat.type == "private", StaffOnly("broadcast.send"), StaffOnly("settings.write")
)
async def handle(
    message: Message,
    command: CommandObject,
    session: AsyncSession,
    shop: Shop,
    staff: StaffIdentity,
    t: Texts,
    bot: Bot,
) -> None:
    if not message.from_user:
        return
    fa = t.locale == "fa"
    actions = extensions()
    parts = (command.args or "").split(maxsplit=2)
    if not parts:
        channels = await session.scalars(
            select(TrustChannel)
            .where(TrustChannel.shop_id == shop.id, TrustChannel.is_active.is_(True))
            .order_by(TrustChannel.id)
        )
        lines = [t("post_common_active_trust_channels"), "/postreview"]
        lines.extend(f"{c.id} · {c.title or c.chat_id}" for c in channels)
        lines.append(t("post_common_replace_id_with_the_channel_number_a"))
        for key, module in actions.items():
            lines.append(f"/post ID {key} " + module.HELP[0 if fa else 1])
        lines.append(t("post_common_one_button_per_line"))
        lines.append("+ label | https://example.org")
        page = ""
        for line in lines:
            if len(page) + len(line) > 3800:
                await message.answer(page, parse_mode=None)
                page = ""
            page += line + "\n"
        await message.answer(page, parse_mode=None)
        return
    try:
        if len(parts) < 2 or parts[1] not in actions:
            raise ValueError
        channel = await session.scalar(
            select(TrustChannel).where(
                TrustChannel.shop_id == shop.id,
                TrustChannel.id == number(parts[0]),
                TrustChannel.is_active.is_(True),
            )
        )
        if not channel:
            raise PermissionError
        action = actions[parts[1]]
        ctx = Post(session, bot, shop.id, channel, message.from_user.id, message, fa)
        await check_access(bot, ctx.chat, ctx.user, action.RIGHT)
        result = await action.run(ctx, parts[2] if len(parts) > 2 else "")
        await record(
            session,
            shop_id=shop.id,
            actor=Actor("staff", staff.id),
            action="channel." + parts[1],
            entity="trust_channel",
            entity_id=channel.id,
            after={"operator": ctx.user, "request": message.message_id},
        )
        await session.commit()
    except ValueError:
        result = t("post_common_invalid_input_see_post")
    except PermissionError:
        result = t("post_common_inactive_channel_or_insufficient_per")
    except TelegramAPIError:
        result = t("post_common_unconfirmed_check_the_channel_before")
    await message.answer(result, parse_mode=None)


@router.channel_post()
async def automatic(message: Message, session: AsyncSession, shop: Shop, bot: Bot) -> None:
    from .auto import install

    await install(message, session, shop, bot)


@router.chat_member(F.chat.type == "channel")
async def track_member(event: ChatMemberUpdated, session: AsyncSession, shop: Shop) -> None:
    from .members import joined

    await joined(session, shop, event)


@router.my_chat_member(F.chat.type == "channel")
async def propose_channel(event: ChatMemberUpdated, session: AsyncSession, shop: Shop) -> None:
    from sqlalchemy.dialects.postgresql import insert

    if event.new_chat_member.status != "administrator" or event.old_chat_member.status == "administrator":
        return
    cid = await session.scalar(
        insert(TrustChannel)
        .values(
            shop_id=shop.id,
            chat_id=event.chat.id,
            title=(event.chat.title or "")[:96],
            is_active=False,
            kinds=[],
        )
        .on_conflict_do_nothing(index_elements=["shop_id", "chat_id"])
        .returning(TrustChannel.id)
    )
    if cid:
        await record(
            session,
            shop_id=shop.id,
            actor=Actor("telegram", event.from_user.id),
            action="channel.proposed",
            entity="trust_channel",
            entity_id=cid,
        )


@router.message(
    Command("postreview"), F.chat.type == "private", StaffOnly("settings.write"), StaffOnly("broadcast.send")
)
async def review_channel(
    message: Message, command: CommandObject, session: AsyncSession, shop: Shop, bot: Bot
) -> None:
    if not message.from_user:
        return
    query = select(TrustChannel).where(
        TrustChannel.shop_id == shop.id,
        TrustChannel.is_active.is_(False),
        TrustChannel.id.in_(
            select(AuditLog.entity_id).where(
                AuditLog.shop_id == shop.id, AuditLog.action == "channel.proposed"
            )
        ),
        ~TrustChannel.id.in_(
            select(AuditLog.entity_id).where(
                AuditLog.shop_id == shop.id,
                AuditLog.action.in_(["channel.approve", "channel.reject"]),
                AuditLog.entity_id.is_not(None),
            )
        ),
    )
    args = (command.args or "").split()
    if len(args) != 2 or args[0] not in ("approve", "reject") or not args[1].isdecimal() or len(args[1]) > 18:
        rows = await session.scalars(query.order_by(TrustChannel.id).limit(20))
        await message.answer(
            "/postreview approve ID · /postreview reject ID\n"
            + "\n".join(f"{c.id} · {c.chat_id} · {c.title}" for c in rows),
            parse_mode=None,
        )
        return
    c = await session.scalar(query.where(TrustChannel.id == int(args[1])).with_for_update())
    if not c:
        return
    if args[0] == "approve":
        try:
            await check_access(bot, c.chat_id, message.from_user.id, "can_edit_messages")
        except (TelegramAPIError, PermissionError):
            await message.answer("⛔")
            return
        c.is_active = True
    await record(
        session,
        shop_id=shop.id,
        actor=Actor("telegram", message.from_user.id),
        action="channel." + args[0],
        entity="trust_channel",
        entity_id=c.id,
    )
    await session.commit()
    await message.answer(f"✓ {c.id}")
