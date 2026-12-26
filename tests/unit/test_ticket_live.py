from paurubot.bot import ticket_live as live


def test_safe_transcript():
    assert live.transcript(["a", "<b>b</b>"]) == "a\n\n<b>b</b>"
    assert live.transcript(["x" * 40, "<b>b</b>"], 20) == "…\n<b>b</b>"
    assert live.transcript(["<b>name</b>" + "&amp;" * 30], 11) == "…&amp;&amp;"


async def test_presence():
    from paurubot import kv

    await kv.mark(live.key(1, 2), 60, "3:staff:4:5")
    assert await live.active(1, 2, 3, 4, "staff") == 5
    assert not await live.active(1, 2, 3, 4, "customer")
    assert not await live.active(1, 2, 3, 44, "staff")
    assert not await live.active(1, 2, 33, 4, "staff")
    assert not await live.active(11, 2, 3, 4, "staff")
    await live.leave(1, 2)
    assert not await live.active(1, 2, 3, 4, "staff")


async def test_staff_updates_only_matching_view(monkeypatch):
    from types import SimpleNamespace
    from unittest.mock import AsyncMock

    from paurubot import kv
    from paurubot.bot import context
    from paurubot.bot.routers import admin
    from paurubot.notifications import telegram

    bot = SimpleNamespace(id=123, edit_message_text=AsyncMock())
    ticket = SimpleNamespace(shop_id=8, id=90, status="open")
    monkeypatch.setattr(telegram, "bot_for", AsyncMock(return_value=bot))
    monkeypatch.setattr(context, "resolve_staff", AsyncMock(return_value=SimpleNamespace(can=lambda p: True)))
    monkeypatch.setattr(admin, "_ticket_view", AsyncMock(return_value=("new", None)))
    await kv.mark(live.key(8, 2), 60, "123:staff:90:55")
    assert await live.refresh_staff(None, ticket, 2, None)
    assert bot.edit_message_text.await_args.kwargs["message_id"] == 55
    await live.leave(8, 2)
    assert not await live.refresh_staff(None, ticket, 2, None)
    assert bot.edit_message_text.await_count == 1


def test_preview():
    assert live.preview("title", "<b>&") == "title\n\n&lt;b&gt;&amp;"
    assert live.preview("title", "x" * 90, 10) == "title\n\nxx…"


async def test_customer_window(monkeypatch):
    from types import SimpleNamespace
    from unittest.mock import AsyncMock

    from paurubot import kv
    from paurubot.notifications import telegram

    monkeypatch.setattr(telegram, "bot_for", AsyncMock(return_value=SimpleNamespace(id=3)))
    ticket = SimpleNamespace(shop_id=5, id=2, status="answered")
    await kv.mark(live.key(5, 4), 60, "3:customer:2:55")
    assert await live.customer_active(ticket, 4)
    assert not await live.customer_active(ticket, 9)
    ticket.status = "closed"
    assert not await live.customer_active(ticket, 4)
