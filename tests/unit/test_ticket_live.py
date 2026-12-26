from paurubot.bot import ticket_live as live


def test_safe_transcript():
    assert live.transcript(["a", "<b>b</b>"]) == "a\n\n<b>b</b>"
    assert live.transcript(["x" * 40, "<b>b</b>"], 20) == "…\n<b>b</b>"
    assert live.transcript(["<b>name</b>" + "&amp;" * 30], 11) == "…&amp;&amp;"
