"""Presentation-only subscription parsing. Never contact the listed hosts."""

import base64
import ipaddress
import json
from urllib.parse import parse_qs, urlsplit


def telegram_proxy(link: str) -> str | None:
    if len(link) > 2048 or any(c.isspace() or ord(c) < 32 for c in link):
        return None
    try:
        u = urlsplit(link)
        if u.scheme == "tg" and u.path in {"", "/"}:
            kind = u.netloc.lower()
        elif u.scheme in {"http", "https"} and u.netloc.lower() in {"t.me", "telegram.me"}:
            kind = u.path.removeprefix("/").removesuffix("/").lower()
        else:
            return None
        if kind not in {"socks", "proxy"}:
            return None
        params = parse_qs(u.query, max_num_fields=20)
        if not params.get("server") or not 0 < int(params.get("port", ["0"])[0]) <= 65535:
            return None
        if kind == "proxy" and not params.get("secret"):
            return None
        return f"https://t.me/{kind}?{u.query}"
    except ValueError:
        return None


def _local(link: str) -> bool | None:
    try:
        url = urlsplit(link)
        proxy = telegram_proxy(link)
        if proxy:
            host: str | None = parse_qs(url.query)["server"][0]
        elif url.scheme == "vmess" and "@" not in url.netloc:
            encoded = url.netloc + url.path
            if len(encoded) > 32768:
                return None
            data = json.loads(base64.urlsafe_b64decode(encoded + "=" * (-len(encoded) % 4)))
            host = data.get("add") if isinstance(data, dict) else None
        elif url.scheme in {
            "vmess",
            "vless",
            "trojan",
            "ss",
            "ssr",
            "hysteria",
            "hysteria2",
            "hy2",
            "tuic",
            "socks",
        }:
            host = url.hostname
        else:
            return None
        if not isinstance(host, str) or not host.strip():
            return None
        host = host.strip().strip("[]").lower().rstrip(".")
        if host == "localhost" or host.endswith(".localhost"):
            return True
        try:
            address = ipaddress.ip_address(host)
        except ValueError:
            return False if "." in host else None
        return address.is_loopback or address.is_unspecified
    except (ValueError, RecursionError):
        return None


def visible_links(links: list[str]) -> list[str]:
    flags = [_local(link) for link in links]
    if False not in flags:
        return links
    return [link for link, local in zip(links, flags, strict=True) if not local]
