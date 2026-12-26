from __future__ import annotations

from aiogram.fsm.state import State, StatesGroup


class ShopStates(StatesGroup):
    label = State()
    discount = State()
    extra_amount = State()
    custom_gb = State()
    custom_days = State()
    bulk_count = State()
    username = State()


class WalletStates(StatesGroup):
    amount = State()
    receipt = State()
    gift = State()
    transfer_to = State()
    transfer_amount = State()
    card_number = State()
    card_photo = State()


class AccountStates(StatesGroup):
    amount = State()  # a typed amount of extra GB or days for a panel admin account
    renew_days = State()  # a custom renewal: its days, then its GB
    renew_gb = State()
    discount = State()  # a discount code on an admin account order


class ServiceStates(StatesGroup):
    rename = State()
    claim = State()
    lookup = State()


class TicketStates(StatesGroup):
    subject = State()
    message = State()
    reply = State()


class ResellerStates(StatesGroup):
    application = State()
    search = State()
    sub_telegram_id = State()
    sub_discount = State()


class ResaleBotStates(StatesGroup):
    broadcast = State()
    token = State()
    markup = State()
    support = State()
    card = State()
    plan_price = State()
    discount_code = State()


class ResaleCustomizeStates(StatesGroup):
    text = State()
    logo = State()
    channel = State()


class AdminStates(StatesGroup):
    lookup = State()
    order_lookup = State()
    bulk_service_value = State()
    adjust = State()
    broadcast = State()
    reject_reason = State()
    ticket_decision = State()
    ticket_reply = State()
    ticket_note = State()
    message = State()
    plan_price = State()
    bulk_price = State()
    setting_value = State()
    gift_amount = State()
    broadcast_button = State()
    broadcast_idle = State()  # days without the bot, for the "idle" audience (Foxima parity)
    premium_emoji = State()
    emoji_pack = State()
    start_media = State()
    buy_banner = State()
    rbot_token = State()
    service_note = State()
    config_value = State()
    reseller_limit = State()
    card_account = State()
    code_new = State()
    panel_value = State()
    growth_value = State()
    prize_new = State()
    lottery_new = State()
    lottery_prize = State()
    extra_value = State()
    account_move = State()
    reseller_price = State()
    reseller_expiry = State()
