from types import SimpleNamespace
from unittest.mock import AsyncMock

from paurubot.bot.posts import Post
from paurubot.bot.posts.track import run
from paurubot.db.models import TrustChannel
from tests import factories


async def test_track(session):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    channel = TrustChannel(shop_id=shop.id, chat_id=-100111, title="Test")
    session.add(channel)
    await session.flush()
    bot = AsyncMock()
    bot.send_message.return_value = SimpleNamespace(message_id=501)
    ctx = Post(
        session, bot, shop.id, channel, 42, SimpleNamespace(message_id=111, reply_to_message=None), False
    )  # type: ignore[arg-type]
    from paurubot.bot.posts.track import visit

    bot.me.return_value = SimpleNamespace(username="testbot")
    await run(ctx, "55 Open")
    link = bot.edit_message_reply_markup.await_args.kwargs["reply_markup"].inline_keyboard[0][0].url
    code = link.split("post_")[1]
    for uid, new in [(1, True), (1, False), (2, False)]:
        await visit(session, shop.id, uid, code, new)
    assert await run(ctx, "55 stats") == "Taps 0 · Purchases 0 · Entries 3 · Unique 2 · New customers 1"
    assert await run(ctx, "56 stats") == "Taps 0 · Purchases 0 · Entries 0 · Unique 0 · New customers 0"
    from paurubot.bot.posts.track import tap
    from paurubot.db.models import Order, OrderKind, OrderStatus

    customer = await factories.customer(session, shop)
    await visit(session, shop.id, customer.id, code, False)
    await run(ctx, "56 tap Join")
    callback = (
        bot.edit_message_reply_markup.await_args.kwargs["reply_markup"].inline_keyboard[0][0].callback_data
    )
    query = SimpleNamespace(
        message=SimpleNamespace(message_id=56, chat=SimpleNamespace(id=channel.chat_id)),
        data=callback,
        answer=AsyncMock(),
    )
    await tap(query, bot, shop, customer, True, session)
    query.answer.assert_awaited_once()
    await visit(session, shop.id, customer.id, callback[8:], False)
    for _ in range(2):
        session.add(
            Order(
                shop_id=shop.id,
                customer_id=customer.id,
                kind=OrderKind.PURCHASE,
                status=OrderStatus.COMPLETED,
                amount=1000,
            )
        )
    await session.flush()
    assert "Purchases 0" in await run(ctx, "55 stats")
    assert await run(ctx, "56 stats") == "Taps 1 · Purchases 1 · Entries 1 · Unique 1 · New customers 1"


async def test_channel_auto(session):
    from aiogram.types import Message

    from paurubot.bot.posts import auto

    shop = await factories.shop(session)
    channel = TrustChannel(shop_id=shop.id, chat_id=-100321, title="test")
    session.add(channel)
    await session.flush()
    bot = AsyncMock()
    bot.me.return_value = SimpleNamespace(username="testbot")
    msg = Message.model_validate(
        dict(message_id=55, date=1, chat=dict(id=channel.chat_id, type="channel"), text="news")
    )
    ctx = Post(session, bot, shop.id, channel, 88, msg, False)
    await auto.install(msg, session, shop, bot)
    bot.edit_message_reply_markup.assert_not_awaited()
    await auto.run(ctx, "Open")
    await auto.install(msg, session, shop, bot)
    bot.edit_message_reply_markup.assert_awaited_once()
    voice = msg.model_copy(update={"text": None, "voice": SimpleNamespace()})
    await auto.install(voice, session, shop, bot)
    assert bot.edit_message_reply_markup.await_count == 2
    bot.edit_message_reply_markup.reset_mock()
    await auto.install(msg.model_copy(update={"media_group_id": "album"}), session, shop, bot)
    bot.edit_message_reply_markup.assert_not_awaited()
    await auto.install(msg, session, shop, bot)
    from paurubot.bot.posts import markup

    original = markup([("Website", "https://example.com")])
    await auto.install(msg.model_copy(update={"reply_markup": original}), session, shop, bot)
    combined = bot.edit_message_reply_markup.await_args.kwargs["reply_markup"]
    assert combined.inline_keyboard[0] == original.inline_keyboard[0]
    assert combined.inline_keyboard[1][0].text == "Open"
    bot.edit_message_reply_markup.reset_mock()
    await auto.install(msg.model_copy(update={"reply_markup": combined}), session, shop, bot)
    bot.edit_message_reply_markup.assert_not_awaited()
    await auto.install(msg, session, shop, bot)
    await auto.run(ctx, "off")
    await auto.install(msg, session, shop, bot)
    bot.edit_message_reply_markup.assert_awaited_once()


async def test_auto_mode(session):
    from paurubot.bot.posts import auto
    from paurubot.db.models import ShopSetting

    shop = await factories.shop(session)
    channel = TrustChannel(shop_id=shop.id, chat_id=-100355)
    session.add(channel)
    await session.flush()
    ctx = Post(session, AsyncMock(), shop.id, channel, 33, AsyncMock(), False)
    assert await auto.run(ctx, "") == "off"
    for mode in ("tap", "link"):
        await auto.run(ctx, mode + " Open")
        assert await auto.run(ctx, "") == mode + " Open"
        row = await session.get(ShopSetting, (shop.id, f"post_auto_{channel.id}"), populate_existing=True)
        assert row.value["tap"] == (mode == "tap")
        assert row.value["title"] == "Open"


async def test_post_invite(session):
    from paurubot.bot.posts import members

    shop = await factories.shop(session)
    c = TrustChannel(shop_id=shop.id, chat_id=-100244)
    session.add(c)
    await session.flush()
    bot = AsyncMock()
    ctx = Post(session, bot, shop.id, c, 42, AsyncMock(), False)
    link = SimpleNamespace(invite_link="https://t.me/+example")
    bot.create_chat_invite_link.return_value = link
    assert await members.run(ctx, "45 link") == link.invite_link
    ev = SimpleNamespace(
        chat=SimpleNamespace(id=c.chat_id),
        old_chat_member=SimpleNamespace(status="left"),
        new_chat_member=SimpleNamespace(status="member", user=SimpleNamespace(id=321, is_bot=False)),
        invite_link=link,
    )
    for _ in range(2):
        await members.joined(session, shop, ev)
    assert (await members.run(ctx, "45 stats")).endswith("· 1")
    assert (await members.run(ctx, "46 stats")).endswith("· 0")


async def test_pending_channel(session):
    from sqlalchemy import select

    from paurubot.bot.posts import propose_channel, review_channel

    shop = await factories.shop(session)
    ev = SimpleNamespace(
        chat=SimpleNamespace(id=-100122, title="Proposed"),
        from_user=SimpleNamespace(id=77),
        old_chat_member=SimpleNamespace(status="left"),
        new_chat_member=SimpleNamespace(status="administrator"),
    )
    for _ in range(2):
        await propose_channel(ev, session, shop)
    c = (await session.scalars(select(TrustChannel).where(TrustChannel.shop_id == shop.id))).one()
    assert not c.is_active and c.kinds == []
    bot = AsyncMock()
    bot.get_chat.return_value = SimpleNamespace(type="channel")
    bot.get_chat_member.return_value = SimpleNamespace(status="creator")
    msg = SimpleNamespace(answer=AsyncMock(), from_user=SimpleNamespace(id=42))
    await review_channel(msg, SimpleNamespace(args=f"approve {c.id}"), session, shop, bot)
    assert c.is_active and c.kinds == []
