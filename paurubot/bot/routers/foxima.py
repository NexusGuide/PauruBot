"""Telegram bot handlers & Anti-Spam middleware for the Foxima Full-Parity Extension Pack."""

from __future__ import annotations

from collections.abc import Awaitable, Callable
from typing import Any

from aiogram import BaseMiddleware, F, Router
from aiogram.filters.callback_data import CallbackData
from aiogram.fsm.context import FSMContext
from aiogram.fsm.state import State, StatesGroup
from aiogram.types import CallbackQuery, Message, TelegramObject
from aiogram.utils.keyboard import InlineKeyboardBuilder
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.db.models import Customer, Panel, Service
from paurubot.foxima import security as fx_sec
from paurubot.foxima import services_ext as fx_svc
from paurubot.foxima import ux as fx_ux
from paurubot.foxima.outages import OPERATORS, PROVINCES
from paurubot.i18n import Texts
from paurubot.panels import PanelError, PanelRef
from paurubot.panels import registry as panel_registry
from paurubot.payments.providers.foxima_gateways import extract_tx_hash

router = Router(name="foxima")


class FoximaCb(CallbackData, prefix="fx"):
    action: str
    id: int = 0


class FoximaStates(StatesGroup):
    service_note = State()
    region = State()
    networks = State()
    configs = State()
    service_dispute = State()
    external_renewal_username = State()
    crypto_hash = State()


class AntiSpamMiddleware(BaseMiddleware):
    """Per-shop configurable anti-spam sliding window & temporary mute middleware."""

    async def __call__(
        self,
        handler: Callable[[TelegramObject, dict[str, Any]], Awaitable[Any]],
        event: TelegramObject,
        data: dict[str, Any],
    ) -> Any:
        cfg = data.get("cfg") or {}
        if not cfg.get("antispam_enabled"):
            return await handler(event, data)
        if data.get("staff") is not None:
            return await handler(event, data)
        user = getattr(event, "from_user", None)
        customer = data.get("customer")
        if user is None or customer is None:
            return await handler(event, data)
        verdict = fx_sec.antispam.check(
            shop_id=int(customer.shop_id),
            telegram_id=int(user.id),
            max_messages=int(cfg.get("antispam_max_messages") or 8),
            window_seconds=int(cfg.get("antispam_window_seconds") or 10),
            mute_seconds=int(cfg.get("antispam_mute_seconds") or 60),
        )
        if verdict.allowed:
            return await handler(event, data)
        texts: Texts | None = data.get("t")
        if texts is not None and verdict.just_muted and isinstance(event, Message):
            await event.answer(texts("fx_muted", seconds=verdict.muted_seconds_left))
        elif texts is not None and isinstance(event, CallbackQuery):
            await event.answer(texts("fx_muted_wait", seconds=verdict.muted_seconds_left), show_alert=True)
        return None


async def send_section_media(
    message: Message,
    session: AsyncSession,
    *,
    shop_id: int,
    section_id: str,
    text: str,
    reply_markup: Any = None,
) -> Message:
    """Send a section's configured photo/GIF/sticker banner (10-section media) with text fallback."""
    media = await fx_ux.get_section_media(session, shop_id, section_id)
    if media is None or not media.file_id:
        return await message.answer(text, reply_markup=reply_markup)
    caption = media.caption or text
    if media.media_type == "photo":
        return await message.answer_photo(media.file_id, caption=caption, reply_markup=reply_markup)
    if media.media_type == "animation":
        return await message.answer_animation(media.file_id, caption=caption, reply_markup=reply_markup)
    if media.media_type == "video":
        return await message.answer_video(media.file_id, caption=caption, reply_markup=reply_markup)
    if media.media_type == "sticker":
        decor = await message.answer_sticker(media.file_id)
        if message.from_user is not None:
            await fx_ux.record_decor_message(
                session, shop_id=shop_id, telegram_id=message.from_user.id, message_id=decor.message_id
            )
    return await message.answer(text, reply_markup=reply_markup)


async def send_section_banner(
    message: Message, session: AsyncSession, *, shop_id: int, section_id: str
) -> bool:
    """Send only on entry, once per section and update. Leave the screen intact on failure."""
    from aiogram.exceptions import TelegramAPIError

    from paurubot import kv

    if message.chat.type != "private" or not message.bot:
        return False
    key = f"decor:{shop_id}:{message.bot.id}:{message.chat.id}:{section_id}"
    results = session.info.setdefault("section_banners", {})
    if key in results:
        return bool(results[key])
    results[key] = False
    media = await fx_ux.get_section_media(session, shop_id, section_id)
    if not media or not media.file_id:
        return False
    caption = media.caption or None
    try:
        if media.media_type == "photo":
            sent = await message.answer_photo(media.file_id, caption=caption)
        elif media.media_type == "animation":
            sent = await message.answer_animation(media.file_id, caption=caption)
        elif media.media_type == "video":
            sent = await message.answer_video(media.file_id, caption=caption)
        elif media.media_type == "sticker":
            sent = await message.answer_sticker(media.file_id)
        else:
            return False
    except TelegramAPIError:
        return False
    results[key] = True
    if not session.info.get("clean_section_banners", False):
        return True
    try:
        previous = (await kv.marked([key])).get(key)
        await kv.mark(key, 48 * 3600, str(sent.message_id))
        if previous and previous.isdigit() and int(previous) not in {sent.message_id, message.message_id}:
            await message.bot.delete_message(message.chat.id, int(previous))
    except Exception:
        # Cosmetic cleanup must not prevent the actual menu or checkout.
        pass
    return True


@router.callback_query(FoximaCb.filter(F.action == "note"))
async def ask_service_note(call: CallbackQuery, callback_data: FoximaCb, state: FSMContext, t: Texts) -> None:
    await state.set_state(FoximaStates.service_note)
    await state.update_data(fx_service_id=callback_data.id)
    if call.message:
        await call.message.answer(t("fx_note_prompt"))
    await call.answer()


@router.message(FoximaStates.service_note, F.text)
async def save_service_note(
    message: Message, session: AsyncSession, customer: Customer, state: FSMContext, t: Texts
) -> None:
    data = await state.get_data()
    service_id = int(data.get("fx_service_id") or 0)
    await state.clear()
    svc = await session.scalar(
        select(Service).where(Service.id == service_id, Service.customer_id == customer.id)
    )
    if svc is None:
        await message.answer(t("fx_service_not_found"))
        return
    row = await fx_svc.set_customer_service_note(
        session,
        shop_id=customer.shop_id,
        service_id=svc.id,
        customer_id=customer.id,
        note_text=message.text or "",
    )
    await message.answer(t("fx_note_saved", note=row.note))


@router.callback_query(FoximaCb.filter(F.action == "dispute"))
async def ask_service_dispute(
    call: CallbackQuery, callback_data: FoximaCb, state: FSMContext, t: Texts
) -> None:
    if not isinstance(call.message, Message):
        await call.answer()
        return
    kb = InlineKeyboardBuilder()
    for i in range(len(PROVINCES)):
        kb.button(
            text=t(f"outage_region_{i}"), callback_data=FoximaCb(action=f"region{i}", id=callback_data.id)
        )
    kb.button(text=t("outage_skip"), callback_data=FoximaCb(action="region99", id=callback_data.id))
    prompt = await call.message.answer(t("outage_region"), reply_markup=kb.adjust(2).as_markup())
    await state.set_state(FoximaStates.region)
    await state.set_data({"fx_service_id": callback_data.id, "prompt": prompt.message_id, "operators": []})
    await call.answer()


@router.callback_query(FoximaStates.region, FoximaCb.filter(F.action.startswith("region")))
@router.callback_query(FoximaStates.configs, FoximaCb.filter(F.action == "backNetworks"))
@router.callback_query(FoximaStates.networks, FoximaCb.filter(F.action.startswith("network")))
async def outage_selection(call: CallbackQuery, callback_data: FoximaCb, state: FSMContext, t: Texts) -> None:
    data = await state.get_data()
    await call.answer()
    if (
        not isinstance(call.message, Message)
        or call.message.message_id != data.get("prompt")
        or callback_data.id != data.get("fx_service_id")
    ):
        return
    action = callback_data.action
    chosen = list(data["operators"])
    if action.startswith("region"):
        regions = {f"region{i}": name for i, name in enumerate(PROVINCES)}
        if action not in regions and action != "region99":
            return
        await state.update_data(province=regions.get(action))
        await state.set_state(FoximaStates.networks)
    elif action == "backNetworks":
        await state.set_state(FoximaStates.networks)
    elif action == "networkDone":
        await call.message.edit_text(t("fx_dispute_prompt"))
        await state.set_state(FoximaStates.service_dispute)
        return
    else:
        options = {f"network{i}": name for i, name in enumerate(OPERATORS)}
        if action not in options:
            return
        name = options[action]
        if name in chosen:
            chosen.remove(name)
        else:
            chosen.append(name)
        await state.update_data(operators=chosen)
    kb = InlineKeyboardBuilder()
    for i, name in enumerate(OPERATORS):
        kb.button(
            text=("✅ " if name in chosen else "") + t(f"outage_network_{i}"),
            callback_data=FoximaCb(action=f"network{i}", id=callback_data.id),
        )
    kb.button(text=t("outage_config"), callback_data=FoximaCb(action="configs", id=callback_data.id))
    kb.button(
        text=t("outage_next" if chosen else "outage_skip"),
        callback_data=FoximaCb(action="networkDone", id=callback_data.id),
    )
    kb.adjust(2)
    await call.message.edit_text(t("outage_networks"), reply_markup=kb.as_markup())


@router.callback_query(FoximaStates.networks, FoximaCb.filter(F.action == "configs"))
@router.callback_query(FoximaStates.configs, FoximaCb.filter(F.action.startswith("pick")))
async def outage_configs(
    call: CallbackQuery,
    callback_data: FoximaCb,
    state: FSMContext,
    t: Texts,
    session: AsyncSession,
    customer: Customer,
) -> None:
    from paurubot.provisioning import lifecycle

    await call.answer()
    data = await state.get_data()
    if (
        not isinstance(call.message, Message)
        or call.message.message_id != data.get("prompt")
        or callback_data.id != data.get("fx_service_id")
    ):
        return
    action = callback_data.action
    page = data.get("config_page", 0)
    if action in {"pickPrev", "pickNext"}:
        labels = data["labels"]
        page += 1 if action == "pickNext" else -1
        if not 0 <= page * 10 < len(labels):
            return
    elif action.startswith("pick"):
        choices = {
            f"pick{i}": label
            for i, label in enumerate(data.get("labels", [])[page * 10 : page * 10 + 10], page * 10)
        }
        if action != "pickSkip" and action not in choices:
            return
        selected = choices.get(action)
        hint = t("outage_chosen", label=selected, limit=1997 - len(selected)) + "\n" if selected else ""
        await call.message.edit_text(hint + t("fx_dispute_prompt"))
        await state.update_data(config=selected)
        await state.set_state(FoximaStates.service_dispute)
        return
    else:
        page = 0
        svc = await session.scalar(
            select(Service)
            .join(Panel, Panel.id == Service.panel_id)
            .where(
                Service.shop_id == customer.shop_id,
                Service.customer_id == customer.id,
                Service.id == callback_data.id,
                Service.deleted_at.is_(None),
                Panel.national_mode.is_(False),
            )
        )
        items: list[str] = []
        if svc and svc.subscription_url:
            try:
                items = await lifecycle.links(session, svc)
            except (PanelError, OSError, ValueError):
                items = []
        labels = []
        for i, item in enumerate(items):
            scheme = item.partition("://")[0].lower()
            protocol = (
                scheme
                if scheme in {"vless", "vmess", "ss", "trojan", "hysteria2", "tuic", "wireguard"}
                else "config"
            )
            label = f"#{i + 1} {protocol}"
            labels.append(label)
    kb = InlineKeyboardBuilder()
    for i, label in enumerate(labels[page * 10 : page * 10 + 10], page * 10):
        kb.button(text=label, callback_data=FoximaCb(action=f"pick{i}", id=callback_data.id))
    if page:
        kb.button(text="◀", callback_data=FoximaCb(action="pickPrev", id=callback_data.id))
    if (page + 1) * 10 < len(labels):
        kb.button(text="▶", callback_data=FoximaCb(action="pickNext", id=callback_data.id))
    kb.button(text=t("outage_back"), callback_data=FoximaCb(action="backNetworks", id=callback_data.id))
    kb.button(text=t("outage_skip"), callback_data=FoximaCb(action="pickSkip", id=callback_data.id))
    kb.adjust(2)
    await call.message.edit_text(
        t("outage_config" if labels else "outage_missing"), reply_markup=kb.as_markup()
    )
    await state.update_data(labels=labels, config_page=page)
    await state.set_state(FoximaStates.configs)


@router.message(FoximaStates.service_dispute, F.text)
async def save_service_dispute(
    message: Message, session: AsyncSession, customer: Customer, state: FSMContext, t: Texts
) -> None:
    data = await state.get_data()
    service_id = int(data.get("fx_service_id") or 0)
    prefix = f"[{data['config']}]\n" if data.get("config") else ""
    if not 3 <= len((message.text or "").strip()) <= 2000 - len(prefix):
        await message.answer(t("outage_length"))
        return
    await state.clear()
    svc = await session.scalar(
        select(Service).where(
            Service.shop_id == customer.shop_id, Service.id == service_id, Service.customer_id == customer.id
        )
    )
    if svc is None:
        await message.answer(t("fx_service_not_found"))
        return
    dispute = await fx_svc.create_service_dispute(
        session,
        shop_id=customer.shop_id,
        service_id=svc.id,
        customer_id=customer.id,
        category="connection",
        province=data.get("province"),
        operators=data.get("operators"),
        message=prefix + (message.text or "").strip(),
    )
    await session.commit()
    await message.answer(t("fx_dispute_saved", id=dispute.id))


@router.callback_query(FoximaCb.filter(F.action == "ext_renew"))
async def ask_external_renewal(
    call: CallbackQuery, callback_data: FoximaCb, state: FSMContext, t: Texts
) -> None:
    await state.set_state(FoximaStates.external_renewal_username)
    await state.update_data(fx_panel_id=callback_data.id)
    if call.message:
        await call.message.answer(t("fx_ext_renew_prompt"))
    await call.answer()


@router.message(FoximaStates.external_renewal_username, F.text)
async def lookup_external_renewal(
    message: Message, session: AsyncSession, customer: Customer, state: FSMContext, t: Texts
) -> None:
    data = await state.get_data()
    panel_id = int(data.get("fx_panel_id") or 0)
    await state.clear()
    username = (message.text or "").strip()
    panel = await session.scalar(
        select(Panel).where(
            Panel.id == panel_id, Panel.shop_id == customer.shop_id, Panel.is_active.is_(True)
        )
    )
    if panel is None:
        await message.answer(t("fx_panel_unavailable"))
        return
    try:
        driver = await panel_registry.driver_for(panel)
        user = await driver.get_user(PanelRef(username=username))
    except PanelError:
        await message.answer(t("fx_ext_user_missing"))
        return
    if user is None:
        await message.answer(t("fx_ext_user_missing"))
        return
    await message.answer(t("fx_ext_user_found", username=user.username, status=user.status))


@router.callback_query(FoximaCb.filter(F.action == "crypto_hash"))
async def ask_crypto_hash(call: CallbackQuery, callback_data: FoximaCb, state: FSMContext, t: Texts) -> None:
    await state.set_state(FoximaStates.crypto_hash)
    await state.update_data(fx_payment_id=callback_data.id)
    if call.message:
        await call.message.answer(t("fx_crypto_hash_prompt"))
    await call.answer()


@router.message(FoximaStates.crypto_hash, F.text)
async def receive_crypto_hash(message: Message, state: FSMContext, t: Texts) -> None:
    await state.clear()
    chain_hint, tx_hash = extract_tx_hash(message.text or "")
    if not tx_hash:
        await message.answer(t("fx_crypto_hash_invalid"))
        return
    await message.answer(t("fx_crypto_hash_received", chain=chain_hint or "crypto", hash=tx_hash))
