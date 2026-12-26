import base64
import json

import pytest

from paurubot.panels.config_links import telegram_proxy, visible_links


@pytest.mark.parametrize("prefix", ["tg://", "https://telegram.me/", "https://t.me/", "http://t.me/"])
@pytest.mark.parametrize("kind", ["proxy", "socks"])
def test_proxy(prefix: str, kind: str) -> None:
    params = "server=proxy.example&port=443&" + ("secret=test" if kind == "proxy" else "user=test&pass=a%2Bb")
    assert telegram_proxy(f"{prefix}{kind}?{params}#name") == f"https://t.me/{kind}?{params}"


@pytest.mark.parametrize(
    "prefix",
    [
        "https://other.example/",
        "https://t.me.other.example/",
        "https://t.me@other.example/",
        "https://t.me/path/",
    ],
)
def test_non_telegram(prefix: str) -> None:
    assert telegram_proxy(prefix + "socks?server=test&port=123") is None


def test_mixed_subscription() -> None:
    def vmess(host: str) -> str:
        return "vmess://" + base64.urlsafe_b64encode(json.dumps({"add": host}).encode()).decode().rstrip("=")

    examples = [
        "vless://user@localhost:80",
        "trojan://user@[::1]:443",
        vmess("127.0.0.1"),
        "ss://user@0.0.0.0:443",
    ]
    real = [vmess("edge.example"), "ss://user@10.0.0.1:1234", "vmess://bad!", "unrecognized"]
    assert visible_links(examples + real) == real
    assert visible_links(examples) == examples
    assert visible_links(examples + ["vmess://bad!"]) == examples + ["vmess://bad!"]
    assert visible_links([]) == []
