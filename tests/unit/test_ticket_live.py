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
