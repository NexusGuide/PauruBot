"""Premium emoji (BOT-10), start media and buy banner (BOT-11), menu modes (BOT-12), timed
broadcast pins (GRW-06) and staff notes on services (SVC-16)."""

from __future__ import annotations

from datetime import timedelta

import pytest
from aiogram.fsm.storage.memory import MemoryStorage
from aiogram.methods import SendMessage, SendPhoto, SendSticker
from aiogram.types import MessageEntity
from sqlalchemy import select, update

import paurubot.notifications.handlers  # noqa: F401  (registers the queues)
from paurubot.auth.staff import create_staff
from paurubot.bot import premium_emoji
from paurubot.bot.app import build_dispatcher
from paurubot.bot.callbacks import Admin, Menu
from paurubot.core import settings as shop_settings
from paurubot.db.base import utcnow
from paurubot.db.models import Broadcast, BroadcastPin, Job, JobStatus, Service, ServiceStatus, StaffRole
from paurubot.i18n import Texts
from paurubot.notifications import telegram as notify_telegram
from paurubot.notifications.handlers import audience_conditions
from paurubot.panels import GB
from tests import factories
from tests.bot.test_flows import _customer
from tests.fakes.telegram import callback_update, make_bot, message_update
from tests.unit.test_resellers import drain

FA = Texts("fa")
OWNER = 8201
UID = 8202


@pytest.fixture
async def env(session):  # type: ignore[no-untyped-def]
    await session.execute(update(Job).where(Job.status == JobStatus.QUEUED).values(status=JobStatus.CANCELED))
    shop = await factories.shop(session, "Look")
    panel = await factories.panel(session, shop)
    await create_staff(
        session, shop.id, role=StaffRole.OWNER, username="look_owner", password=None, telegram_id=OWNER
    )
    await session.commit()
    bot, fake = make_bot()
    notify_telegram.set_bot(bot)
    dp = build_dispatcher(MemoryStorage(), shop_id=shop.id)

    async def send(update):  # type: ignore[no-untyped-def]
        await dp.feed_update(bot, update)

    yield {"shop": shop, "panel": panel, "fake": fake, "send": send, "bot": bot}
    notify_telegram.set_bot(None)
    premium_emoji.forget()


async def test_personal_layout(session, env) -> None:  # type: ignore[no-untyped-def]
    from aiogram.methods import EditMessageText

    from paurubot.bot.callbacks import Svc
    from paurubot.bot.service_layout import layout

    send, shop, panel = env["send"], env["shop"], env["panel"]
    await send(message_update(UID, "/start"))
    person = await _customer(session, shop.id, UID)
    assert person
    action = Svc(action="layout_columns", value=2).pack()
    await send(callback_update(UID, action))
    assert (await layout(person))["columns"] == 1
    for name in ("left", "right"):
        session.add(
            Service(
                shop_id=shop.id,
                customer_id=person.id,
                panel_id=panel.id,
                panel_username=name,
                status=ServiceStatus.ACTIVE,
            )
        )
    await session.commit()
    await send(callback_update(UID, action))
    assert (await layout(person))["columns"] == 2
    await send(callback_update(UID, Svc(action="list").pack()))
    kb = env["fake"].last(EditMessageText).reply_markup
    assert any(
        "left" in row[1].text and "right" in row[0].text for row in kb.inline_keyboard if len(row) == 2
    )
    assert (await layout(await factories.customer(session, shop)))["columns"] == 1


async def test_private_qr(env) -> None:  # type: ignore[no-untyped-def]
    send, fake = env["send"], env["fake"]
    await send(message_update(UID, "/start"))
    await send(message_update(UID, "/advanced"))
    assert fake.last(SendMessage).text == FA("advanced_menu")
    await send(callback_update(UID, "advanced:qr"))
    await send(message_update(UID, "x" * 513))
    assert fake.last(SendMessage).text == FA("qr_prompt_text")
    await send(message_update(UID, "a" * 512))
    assert fake.last(SendPhoto).caption == FA("advanced_menu")
    await send(message_update(UID, "/qr hello"))
    assert fake.last(SendPhoto).reply_markup


def test_premium_emoji_text_rewrite() -> None:
    mapping = premium_emoji.clean_map({"🔥": "5368324170671202286", "<b>": "1", "😀": "nope"})
    assert mapping == {"🔥": "5368324170671202286"}
    out = premium_emoji.apply("🔥 hot <code>🔥</code> <b>🔥</b>", mapping)
    assert out.count("<tg-emoji") == 2 and "<code>🔥</code>" in out
    assert premium_emoji.apply(out, mapping) == out  # never wraps twice


async def test_premium_emoji_added_from_the_bot_and_sent(session, env) -> None:  # type: ignore[no-untyped-def]
    send, fake, shop, bot = env["send"], env["fake"], env["shop"], env["bot"]
    await send(message_update(OWNER, "/start"))
    await send(callback_update(OWNER, Admin(section="look", action="emoji_add").pack()))
    entity = MessageEntity(type="custom_emoji", offset=0, length=2, custom_emoji_id="5368324170671202286")
    await send(message_update(OWNER, "🔥", entities=[entity]))
    cfg = await shop_settings.load(session, shop.id, fresh=True)
    assert cfg["premium_emoji_enabled"] and cfg["premium_emojis"] == {"🔥": "5368324170671202286"}
    bot.session.middleware(premium_emoji.PremiumEmojiMiddleware(shop.id))
    await bot.send_message(UID, "🔥 sale")
    assert '<tg-emoji emoji-id="5368324170671202286">' in fake.last(SendMessage).text


async def test_start_media_banner_and_inline_menu(session, env) -> None:  # type: ignore[no-untyped-def]
    send, fake, shop = env["send"], env["fake"], env["shop"]
    await shop_settings.set_many(
        session,
        shop.id,
        {
            "start_media": {"type": "sticker", "file_id": "stk"},
            "buy_banner_file_id": "ban",
            "menu_mode": "inline",
        },
    )
    await session.commit()
    await send(message_update(UID, "/start"))
    assert fake.last(SendSticker).sticker == "stk"
    welcome = fake.last(SendMessage)
    callbacks = [data for _, data in fake.buttons(welcome) if data]
    assert Menu(item="wallet").pack() in callbacks
    await send(callback_update(UID, Menu(item="wallet").pack()))
    assert FA("btn_topup") in [text for text, _ in fake.buttons(fake.last(SendMessage))]
    await send(callback_update(UID, Menu(item="buy").pack()))
    assert any(isinstance(c, SendPhoto) and c.photo == "ban" for c in fake.calls)


async def test_inactive_audience_and_timed_pins(session, env) -> None:  # type: ignore[no-untyped-def]
    send, shop, panel = env["send"], env["shop"], env["panel"]
    await send(message_update(OWNER, "/start"))
    await send(message_update(UID, "/start"))
    idle = await _customer(session, shop.id, UID)
    session.add(
        Service(
            shop_id=shop.id,
            customer_id=idle.id,
            panel_id=panel.id,
            panel_username="u_idle",
            status=ServiceStatus.ACTIVE,
            data_limit=GB,
            online_at=utcnow() - timedelta(days=20),
        )
    )
    await session.commit()
    from sqlalchemy import func

    from paurubot.db.models import Customer

    count = await session.scalar(
        select(func.count(Customer.id)).where(*audience_conditions(shop.id, "inactive"))
    )
    assert count == 1
    await send(callback_update(OWNER, Admin(section="broadcast").pack()))
    await send(message_update(OWNER, "We miss you"))
    row = await session.scalar(select(Broadcast).order_by(Broadcast.id.desc()))
    assert row is not None
    for _ in range(3):  # off -> until unpinned -> 24 h -> 48 h
        await send(callback_update(OWNER, Admin(section="bc", action="pin", id=row.id).pack()))
    await session.refresh(row)
    assert row.audience["pin"] and row.audience["pin_hours"] == 48
    index = ("all", "buyers", "active", "inactive", "never_bought", "resellers").index("inactive")
    await send(callback_update(OWNER, Admin(section="bc", action="aud", id=row.id, page=index).pack()))
    await send(callback_update(OWNER, Admin(section="bc", action="send", id=row.id).pack()))
    await drain(session, "broadcast")
    pin = await session.scalar(select(BroadcastPin))
    assert pin is not None and pin.chat_id == UID and pin.unpin_at is not None
    pin.unpin_at = utcnow() - timedelta(minutes=1)
    await session.commit()
    from paurubot.worker import queue

    await queue.enqueue(session, "broadcast", "unpin", {}, shop_id=shop.id)
    await session.commit()
    await drain(session, "broadcast")
    assert await session.scalar(select(BroadcastPin)) is None


async def test_staff_note_on_a_service(session, env) -> None:  # type: ignore[no-untyped-def]
    send, fake, shop, panel = env["send"], env["fake"], env["shop"], env["panel"]
    await send(message_update(OWNER, "/start"))
    cust = await factories.customer(session, shop)
    service = Service(
        shop_id=shop.id,
        customer_id=cust.id,
        panel_id=panel.id,
        panel_username="u_note",
        status=ServiceStatus.ACTIVE,
    )
    session.add(service)
    await session.commit()
    await send(callback_update(OWNER, Admin(section="svcnote", id=service.id).pack()))
    await send(message_update(OWNER, "paid in cash"))
    await session.refresh(service)
    assert service.staff_note == "paid in cash"
    assert FA("adm_service_note", note="paid in cash") in fake.last(SendMessage).text


async def test_quick_link_opens_its_section(session, env) -> None:  # type: ignore[no-untyped-def]
    """`t.me/<bot>?start=go_<item>` from the panel's quick links opens that part of the bot."""
    send, fake, shop = env["send"], env["fake"], env["shop"]
    await send(message_update(UID, "/start go_wallet"))
    assert FA("btn_topup") in [text for text, _ in fake.buttons(fake.last(SendMessage))]
    # A section that is off, or not a menu item at all, just shows the menu.
    await send(message_update(UID, "/start go_trial"))
    assert FA("btn_topup") not in [text for text, _ in fake.buttons(fake.last(SendMessage))]
    await send(message_update(UID, "/start go_admin"))
    assert FA("btn_topup") not in [text for text, _ in fake.buttons(fake.last(SendMessage))]
    await shop_settings.set_many(session, shop.id, {"trial_enabled": True})
    await session.commit()
    before = len(fake.calls)
    await send(message_update(UID, "/start go_trial"))
    assert len(fake.calls) > before + 1  # the menu, then the trial screen


async def test_keyword_auto_replies(session, env) -> None:  # type: ignore[no-untyped-def]
    """A free message with one of the shop's keywords gets that answer instead of the menu."""
    send, fake, shop = env["send"], env["fake"], env["shop"]
    replies = [
        {"words": ["کند", "قطع"], "text": "لینک اشتراک را یک بار به‌روز کن."},
        {"words": ["iPhone", "آیفون"], "text": "آموزش آیفون"},
    ]
    await shop_settings.set_many(session, shop.id, {"auto_replies": replies})
    await session.commit()
    await send(message_update(UID, "/start"))
    await send(message_update(UID, "سلام سرعتم خیلی کند شده"))
    assert fake.last(SendMessage).text == "لینک اشتراک را یک بار به‌روز کن."
    await send(message_update(UID, "IPHONE setup?"))
    assert fake.last(SendMessage).text == "آموزش آیفون"
    await send(message_update(UID, "چیز دیگری"))
    assert fake.last(SendMessage).text != "آموزش آیفون"  # no keyword: the menu as before
    with pytest.raises(shop_settings.SettingError):
        await shop_settings.set_many(session, shop.id, {"auto_replies": [{"words": [], "text": "x"}]})


async def test_phone_asked_only_before_buying(session, env) -> None:  # type: ignore[no-untyped-def]
    """Settings › phone «before purchase»: the bot opens; a new order asks for the number."""
    from paurubot.core import orders
    from paurubot.db.models import Customer, OrderKind

    send, fake, shop = env["send"], env["fake"], env["shop"]
    await shop_settings.set_many(session, shop.id, {"require_phone": True, "phone_when": "purchase"})
    await session.commit()
    await send(message_update(UID, "/start"))
    assert fake.last(SendMessage).text != FA("phone_required")
    plan = await factories.plan(session, shop, env["panel"])
    customer = await session.scalar(
        select(Customer).where(Customer.shop_id == shop.id, Customer.telegram_id == UID)
    )
    draft = await orders.draft(session, customer, OrderKind.PURCHASE, plan=plan)
    with pytest.raises(orders.OrderError) as caught:
        await orders.create(session, customer, draft)
    assert caught.value.key == "phone_required"
    customer.phone = "989121234567"
    await orders.create(session, customer, draft)
    with pytest.raises(shop_settings.SettingError):
        await shop_settings.set_many(session, shop.id, {"phone_when": "never"})


async def test_forced_referrer(session, env) -> None:  # type: ignore[no-untyped-def]
    """Settings › growth «invite required»: a newcomer needs an inviter's link or code first."""
    from paurubot.db.models import Customer

    send, fake, shop = env["send"], env["fake"], env["shop"]
    await send(message_update(8301, "/start"))  # an existing customer, who will invite
    await shop_settings.set_many(session, shop.id, {"referral_required": True})
    await session.commit()
    await send(message_update(8302, "/start"))
    assert fake.last(SendMessage).text == FA("referral_required")
    await send(message_update(8302, "سلام"))
    assert fake.last(SendMessage).text == FA("referral_required")
    await send(message_update(8302, "999999"))  # not a customer of this shop
    assert fake.last(SendMessage).text == FA("referral_required_invalid")
    await send(message_update(8302, "8301"))  # the inviter's code
    newcomer = await session.scalar(
        select(Customer).where(Customer.shop_id == shop.id, Customer.telegram_id == 8302)
    )
    await session.refresh(newcomer)
    inviter = await session.scalar(
        select(Customer).where(Customer.shop_id == shop.id, Customer.telegram_id == 8301)
    )
    assert newcomer.referrer_id == inviter.id
    await send(message_update(8302, "/start"))
    assert fake.last(SendMessage).text != FA("referral_required")
    # A link carries the code too.
    await send(message_update(8303, "/start ref_8301"))
    third = await session.scalar(
        select(Customer).where(Customer.shop_id == shop.id, Customer.telegram_id == 8303)
    )
    await session.refresh(third)
    assert third.referrer_id == inviter.id and fake.last(SendMessage).text != FA("referral_required")


async def test_customer_adds_a_previous_service_from_the_bot(session, env) -> None:  # type: ignore[no-untyped-def]
    """«Add a previous service» in My services: paste a link or username; it joins or waits."""
    from paurubot.bot.callbacks import Svc
    from paurubot.db.models import Customer, ServiceClaim
    from paurubot.panels import registry
    from tests.fakes.panels import FakeTokenPanel, transport
    from tests.unit.test_importer import _panel_user

    send, fake, shop, panel = env["send"], env["fake"], env["shop"], env["panel"]
    CUID = 55507777  # a real-length Telegram id, as panel notes carry them
    panel_fake = FakeTokenPanel("marzban")
    registry.test_transports[panel.id] = transport(panel_fake)
    try:
        _panel_user(panel_fake, "mine_old", note=f"tg:{CUID}")
        _panel_user(panel_fake, "unknown_old")
        await send(message_update(CUID, "/start"))
        await send(message_update(CUID, FA("btn_services")))
        assert Svc(action="claim").pack() not in [d for _, d in fake.buttons(fake.last(SendMessage)) if d]
        await shop_settings.set_many(session, shop.id, {"service_import_enabled": True})
        await session.commit()
        await send(message_update(CUID, FA("btn_services")))
        assert fake.last(SendMessage).text == FA("no_services")  # still offered when there are none
        assert Svc(action="claim").pack() in [d for _, d in fake.buttons(fake.last(SendMessage)) if d]
        await send(callback_update(CUID, Svc(action="claim").pack()))
        assert fake.last(SendMessage).text == FA("import_ask")
        await send(message_update(CUID, "https://sub.example.com/sub/mine_old"))
        assert fake.last(SendMessage).text == FA("import_added", name="mine_old")
        await send(callback_update(CUID, Svc(action="claim").pack()))
        await send(message_update(CUID, "unknown_old"))
        assert fake.last(SendMessage).text == FA("import_waiting")
        await send(callback_update(CUID, Svc(action="claim").pack()))
        await send(message_update(CUID, "nobody_here"))
        assert fake.last(SendMessage).text == FA("import_not_found")
        customer = await session.scalar(
            select(Customer).where(Customer.shop_id == shop.id, Customer.telegram_id == CUID)
        )
        statuses = sorted(
            await session.scalars(select(ServiceClaim.status).where(ServiceClaim.customer_id == customer.id))
        )
        assert statuses == ["approved", "pending"]
        await send(callback_update(CUID, Svc(action="hide_import").pack()))
        await send(message_update(CUID, FA("btn_services")))
        assert Svc(action="claim").pack() not in [d for _, d in fake.buttons(fake.last(SendMessage))]
        await shop_settings.set_many(session, shop.id, {"service_import_first": True})
        await session.commit()
        await send(message_update(CUID, "/show_import"))
        assert fake.buttons(fake.last(SendMessage))[0][1] == Svc(action="claim").pack()
    finally:
        registry.test_transports.clear()
        registry._cache.clear()


async def test_my_orders_lookup_and_topup_presets(session, env) -> None:  # type: ignore[no-untyped-def]
    """ClockBot parity: the customer's orders in the wallet, a subscription lookup in My services,
    and the shop's own top-up amounts."""
    from aiogram.methods import EditMessageText

    from paurubot.bot.callbacks import Svc, Wallet
    from paurubot.db.models import Customer, Order, OrderKind, OrderStatus, Service, ServiceStatus

    send, fake, shop, panel = env["send"], env["fake"], env["shop"], env["panel"]
    await send(message_update(UID, "/start"))
    customer = await session.scalar(
        select(Customer).where(Customer.shop_id == shop.id, Customer.telegram_id == UID)
    )
    session.add(
        Order(
            shop_id=shop.id,
            customer_id=customer.id,
            kind=OrderKind.PURCHASE,
            status=OrderStatus.COMPLETED,
            base_price=120_000,
            amount=120_000,
        )
    )
    service = Service(
        shop_id=shop.id,
        customer_id=customer.id,
        panel_id=panel.id,
        panel_username="look_me",
        status=ServiceStatus.ACTIVE,
        sub_token="tok-lookup-123456",
    )
    session.add(service)
    await shop_settings.set_many(session, shop.id, {"wallet_topup_presets": [70_000, 300_000]})
    await session.commit()

    await send(callback_update(UID, Wallet(action="orders").pack()))
    assert "120,000" in fake.last(EditMessageText).text
    await send(callback_update(UID, Wallet(action="topup").pack()))
    labels = " ".join(text for text, _ in fake.buttons(fake.last(EditMessageText)))
    assert "70,000" in labels and "300,000" in labels and "50,000" not in labels

    await send(message_update(UID, FA("btn_services")))
    assert Svc(action="lookup").pack() in [d for _, d in fake.buttons(fake.last(SendMessage)) if d]
    await send(callback_update(UID, Svc(action="lookup").pack()))
    assert fake.last(SendMessage).text == FA("lookup_ask")
    await send(message_update(UID, "https://bot.example/sub/tok-lookup-123456"))
    assert "look_me" in fake.last(SendMessage).text
    await send(callback_update(UID, Svc(action="lookup").pack()))
    await send(message_update(UID, "https://bot.example/sub/unknown-token-0000"))
    assert fake.last(SendMessage).text == FA("lookup_not_found")


async def test_connection_guides_per_device(session, env) -> None:  # type: ignore[no-untyped-def]
    """ClockBot parity: guides per device with a picture or video; the customer picks one."""
    from aiogram.methods import SendPhoto

    from paurubot.bot.callbacks import Svc

    send, fake, shop = env["send"], env["fake"], env["shop"]
    guides = [
        {
            "title": "اندروید",
            "text": "v2rayNG را نصب کن.",
            "media_url": "https://cdn.example.com/a.jpg",
            "media_type": "photo",
        },
        {"title": "آیفون", "text": "Streisand را نصب کن.", "link": "https://apps.apple.com/app/x"},
    ]
    await shop_settings.set_many(session, shop.id, {"connection_guides": guides})
    await session.commit()
    await send(message_update(UID, "/start"))
    await send(callback_update(UID, Svc(action="guides").pack()))
    labels = [text for text, _ in fake.buttons(fake.last(SendMessage))]
    assert "اندروید" in labels and "آیفون" in labels
    await send(callback_update(UID, Svc(action="guide", id=0).pack()))
    photo = fake.last(SendPhoto)
    assert photo.photo == "https://cdn.example.com/a.jpg" and "v2rayNG" in (photo.caption or "")
    await send(callback_update(UID, Svc(action="guide", id=1).pack()))
    assert "Streisand" in fake.last(SendMessage).text
    with pytest.raises(shop_settings.SettingError):
        await shop_settings.set_many(
            session, shop.id, {"connection_guides": [{"title": "x", "text": "y", "media_url": "http://bad"}]}
        )


def test_selected_row_count() -> None:
    from paurubot.bot.service_layout import page_shape

    for rows in range(1, 21):
        for columns in range(1, 9):
            height, width = page_shape({"rows": rows, "columns": columns})
            assert height == rows and 1 <= width <= columns and width * height <= 90


async def test_start_effect_reaction_and_emoji(session, env) -> None:  # type: ignore[no-untyped-def]
    from aiogram.methods import SetMessageReaction

    await shop_settings.set_many(
        session,
        env["shop"].id,
        {
            "start_effect": "🎉",
            "start_reaction": "🔥",
            "keyboard_persistent": True,
            "start_media": {"type": "custom_emoji", "text": "🔥", "id": "12345"},
        },
    )
    await session.commit()
    await env["send"](message_update(UID, "/start"))
    fake = env["fake"]
    assert fake.last(SetMessageReaction).is_big
    assert fake.last(SendMessage).message_effect_id == "5046509860389126442"
    assert fake.last(SendMessage).reply_markup.is_persistent
    media = next(c for c in fake.calls if isinstance(c, SendMessage) and c.text == "🔥")
    assert media.entities[0].length == 2
    assert media.entities[0].custom_emoji_id == "12345"


def test_invalid_start_effect() -> None:
    with pytest.raises(shop_settings.SettingError):
        shop_settings._check("start_effect", "unknown")


async def test_media_confirm(session, env) -> None:  # type: ignore[no-untyped-def]
    from aiogram.methods import EditMessageText

    send, fake, shop = env["send"], env["fake"], env["shop"]
    await send(message_update(OWNER, "/start"))
    await shop_settings.set_many(session, shop.id, {"buy_banner_file_id": "abc"})

    async def press(action: str) -> None:
        await send(callback_update(OWNER, Admin(section="look", action=action).pack()))

    await press("banner_preview")
    assert fake.last(SendPhoto).photo == "abc"
    await press("banner_clear")
    confirm = next(d for _, d in fake.buttons(fake.last(EditMessageText)) if d and "banner_clear_ok" in d)
    await press("cancel_delete")
    await send(callback_update(OWNER, confirm))
    assert (await shop_settings.load(session, shop.id, fresh=True))["buy_banner_file_id"] == "abc"
    await press("banner_clear")
    confirm = next(d for _, d in fake.buttons(fake.last(EditMessageText)) if d and "banner_clear_ok" in d)
    await send(callback_update(OWNER, confirm))
    assert not (await shop_settings.load(session, shop.id, fresh=True))["buy_banner_file_id"]


def test_restart_is_opt_in() -> None:
    from aiogram.types import ReplyKeyboardMarkup

    from paurubot.bot.menu import main_menu

    for enabled in (False, True):
        kb = main_menu(FA, {"keyboard_restart": enabled}, is_staff=False)
        assert isinstance(kb, ReplyKeyboardMarkup)
        assert (kb.keyboard[-1][0].text == "/start") == enabled


async def test_pick_reaction(session, env) -> None:  # type: ignore[no-untyped-def]
    from aiogram.methods import EditMessageText

    send = env["send"]
    await send(message_update(OWNER, "/start"))
    await send(callback_update(OWNER, Admin(section="look", action="pick_reaction").pack()))
    buttons = env["fake"].buttons(env["fake"].last(EditMessageText))
    data = next(d for text, d in buttons if "🔥" in text)
    assert data
    await send(callback_update(OWNER, data))
    assert (await shop_settings.load(session, env["shop"].id, fresh=True))["start_reaction"] == "🔥"
    for i, expected in [(-1, "🔥"), (0, "")]:
        await send(callback_update(OWNER, Admin(section="look", action="set_reaction", id=i).pack()))
        assert (await shop_settings.load(session, env["shop"].id, fresh=True))["start_reaction"] == expected


async def test_pick_effect(session, env) -> None:  # type: ignore[no-untyped-def]
    from aiogram.methods import EditMessageText

    send = env["send"]
    await send(message_update(OWNER, "/start"))
    await send(callback_update(OWNER, Admin(section="look", action="pick_effect").pack()))
    buttons = env["fake"].buttons(env["fake"].last(EditMessageText))
    data = next(d for text, d in buttons if "🔥" in text)
    assert data
    await send(callback_update(OWNER, data))
    assert (await shop_settings.load(session, env["shop"].id, fresh=True))["start_effect"] == "🔥"
    for i, expected in [(-1, "🔥"), (0, "")]:
        await send(callback_update(OWNER, Admin(section="look", action="set_effect", id=i).pack()))
        assert (await shop_settings.load(session, env["shop"].id, fresh=True))["start_effect"] == expected


async def test_start_decorations(session, env) -> None:  # type: ignore[no-untyped-def]
    from aiogram.methods import SetMessageReaction

    send, fake = env["send"], env["fake"]
    await send(message_update(OWNER, "/start"))
    await shop_settings.set_many(
        session,
        env["shop"].id,
        {
            "start_reaction": "🔥",
            "start_effect": "🎉",
            "start_media": {"type": "sticker", "file_id": "stored"},
        },
    )
    await session.commit()
    await send(callback_update(OWNER, Admin(section="look", action="toggle_start_decorations").pack()))
    cfg = await shop_settings.load(session, env["shop"].id, fresh=True)
    assert cfg["start_decorations"] is False and cfg["start_reaction"] == "🔥"
    fake.reset()
    await send(message_update(UID, "/start"))
    assert not any(isinstance(item, SetMessageReaction) for item in fake.calls)
    assert fake.last(SendMessage).message_effect_id is None


async def test_start_big_reaction(session, env) -> None:  # type: ignore[no-untyped-def]
    from aiogram.methods import SetMessageReaction

    send, fake = env["send"], env["fake"]
    await send(message_update(OWNER, "/start"))
    await shop_settings.set_many(
        session,
        env["shop"].id,
        {
            "start_reaction": "🔥",
            "start_effect": "🎉",
            "start_media": {"type": "sticker", "file_id": "stored"},
        },
    )
    await session.commit()
    await send(callback_update(OWNER, Admin(section="look", action="toggle_start_big_reaction").pack()))
    cfg = await shop_settings.load(session, env["shop"].id, fresh=True)
    assert cfg["start_big_reaction"] is False and cfg["start_reaction"] == "🔥"
    fake.reset()
    await send(message_update(UID, "/start"))
    assert fake.last(SetMessageReaction).is_big is False


async def test_start_media_enabled(session, env) -> None:  # type: ignore[no-untyped-def]

    send, fake = env["send"], env["fake"]
    await send(message_update(OWNER, "/start"))
    await shop_settings.set_many(
        session,
        env["shop"].id,
        {
            "start_reaction": "🔥",
            "start_effect": "🎉",
            "start_media": {"type": "sticker", "file_id": "stored"},
        },
    )
    await session.commit()
    await send(callback_update(OWNER, Admin(section="look", action="toggle_start_media_enabled").pack()))
    cfg = await shop_settings.load(session, env["shop"].id, fresh=True)
    assert cfg["start_media_enabled"] is False and cfg["start_reaction"] == "🔥"
    fake.reset()
    await send(message_update(UID, "/start"))
    assert not any(isinstance(item, SendSticker) for item in fake.calls)
    assert cfg["start_media"]["file_id"] == "stored"


async def test_try_effect(session, env) -> None:  # type: ignore[no-untyped-def]
    send, fake = env["send"], env["fake"]
    await send(message_update(OWNER, "/start"))
    await shop_settings.set_many(session, env["shop"].id, {"start_effect": "🎉"})
    await session.commit()
    await send(callback_update(OWNER, Admin(section="look", action="try_effect").pack()))
    assert fake.last(SendMessage).message_effect_id == "5046509860389126442"


async def test_start_video_upload_preview_and_delivery(session, env) -> None:  # type: ignore[no-untyped-def]
    from aiogram.methods import SendVideo
    from aiogram.types import Video

    send, fake = env["send"], env["fake"]
    await send(message_update(OWNER, "/start"))
    await send(callback_update(OWNER, Admin(section="look", action="start_set").pack()))
    await send(
        message_update(
            OWNER, video=Video(file_id="clip", file_unique_id="unique", duration=3, width=120, height=120)
        )
    )
    cfg = await shop_settings.load(session, env["shop"].id, fresh=True)
    assert cfg["start_media"] == {"type": "video", "file_id": "clip"}
    await send(callback_update(OWNER, Admin(section="look", action="start_preview").pack()))
    assert fake.last(SendVideo).video == "clip"
    fake.reset()
    await send(message_update(UID, "/start"))
    assert fake.last(SendVideo).video == "clip"


async def test_start_voice_upload_preview_and_delivery(session, env) -> None:  # type: ignore[no-untyped-def]
    from aiogram.methods import SendVoice
    from aiogram.types import Voice

    send, fake = env["send"], env["fake"]
    await send(message_update(OWNER, "/start"))
    await send(callback_update(OWNER, Admin(section="look", action="start_set").pack()))
    await send(
        message_update(
            OWNER,
            voice=Voice(
                file_id="clip",
                file_unique_id="unique",
                duration=3,
            ),
        )
    )
    cfg = await shop_settings.load(session, env["shop"].id, fresh=True)
    assert cfg["start_media"] == {"type": "voice", "file_id": "clip"}
    await send(callback_update(OWNER, Admin(section="look", action="start_preview").pack()))
    assert fake.last(SendVoice).voice == "clip"
    fake.reset()
    await send(message_update(UID, "/start"))
    assert fake.last(SendVoice).voice == "clip"


async def test_start_video_note_upload_preview_and_delivery(session, env) -> None:  # type: ignore[no-untyped-def]
    from aiogram.methods import SendVideoNote
    from aiogram.types import VideoNote

    send, fake = env["send"], env["fake"]
    await send(message_update(OWNER, "/start"))
    await send(callback_update(OWNER, Admin(section="look", action="start_set").pack()))
    await send(
        message_update(
            OWNER, video_note=VideoNote(file_id="clip", file_unique_id="unique", duration=3, length=120)
        )
    )
    cfg = await shop_settings.load(session, env["shop"].id, fresh=True)
    assert cfg["start_media"] == {"type": "video_note", "file_id": "clip"}
    await send(callback_update(OWNER, Admin(section="look", action="start_preview").pack()))
    assert fake.last(SendVideoNote).video_note == "clip"
    fake.reset()
    await send(message_update(UID, "/start"))
    assert fake.last(SendVideoNote).video_note == "clip"


async def test_start_audio_upload_preview_and_delivery(session, env) -> None:  # type: ignore[no-untyped-def]
    from aiogram.methods import SendAudio
    from aiogram.types import Audio

    send, fake = env["send"], env["fake"]
    await send(message_update(OWNER, "/start"))
    await send(callback_update(OWNER, Admin(section="look", action="start_set").pack()))
    await send(
        message_update(
            OWNER,
            audio=Audio(
                file_id="clip",
                file_unique_id="unique",
                duration=3,
            ),
        )
    )
    cfg = await shop_settings.load(session, env["shop"].id, fresh=True)
    assert cfg["start_media"] == {"type": "audio", "file_id": "clip"}
    await send(callback_update(OWNER, Admin(section="look", action="start_preview").pack()))
    assert fake.last(SendAudio).audio == "clip"
    fake.reset()
    await send(message_update(UID, "/start"))
    assert fake.last(SendAudio).audio == "clip"


async def test_new_shop_start_default(session, env) -> None:  # type: ignore[no-untyped-def]
    from aiogram.methods import SetMessageReaction

    await env["send"](message_update(UID, "/start"))
    assert env["fake"].last(SetMessageReaction).reaction[0].emoji == "🔥"
    await shop_settings.set_many(session, env["shop"].id, {"start_reaction": ""})
    await session.commit()
    env["fake"].reset()
    await env["send"](message_update(UID, "/start"))
    assert not any(isinstance(item, SetMessageReaction) for item in env["fake"].calls)
