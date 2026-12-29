"""Branded subscription endpoint /s/<token> (SVC-08).

Client apps keep receiving the panel's subscription body with the usage headers they
understand, so the panel address never reaches customers. Browsers get an app-like page:
usage ring, the config list with per-config copy and QR, the share sheet and import
buttons, in light/dark and RTL/LTR. The old stylesheet stays for the /buy guest pages.
"""

from __future__ import annotations

import logging
import re
from html import escape
from pathlib import Path
from typing import Any
from urllib.parse import unquote

from fastapi import APIRouter, Request
from fastapi.responses import HTMLResponse, Response
from sqlalchemy import select

from paurubot import kv
from paurubot.api.deps import DB
from paurubot.bot.views import qr_base64, qr_png
from paurubot.core import domains
from paurubot.core import settings as shop_settings
from paurubot.core.formatting import days_left, jdate, size
from paurubot.db.base import utcnow
from paurubot.db.models import Customer, Panel, Service, ServiceStatus, Shop
from paurubot.i18n import Texts, texts_for
from paurubot.panels import PanelError, driver_for
from paurubot.panels.registry import delivery_of, formats_of
from paurubot.provisioning import subscription
from paurubot.provisioning.subscription import ALLOWED_SCHEMES, BLOCKED_SCHEMES

log = logging.getLogger(__name__)
router = APIRouter(tags=["subscription"])

RATE_LIMIT = 30
RATE_WINDOW = 60
NO_STORE = {"Cache-Control": "no-store"}

_FONT_DIR = Path(__file__).resolve().parents[2] / "assets" / "fonts"
_FONT_FILES: dict[str, tuple[str, str]] = {
    "font400.ttf": ("Vazirmatn-Regular.ttf", "font/ttf"),
    "font700.ttf": ("Vazirmatn-Bold.ttf", "font/ttf"),
    "font900.ttf": ("Vazirmatn-Black.ttf", "font/ttf"),
}
_fonts: dict[str, bytes] = {}

APP_PLATFORMS: dict[str, tuple[str, ...]] = {
    "hiddify": ("sub_page_android", "sub_page_ios", "sub_page_desktop"),
    "v2rayng": ("sub_page_android",),
    "happ": ("sub_page_android", "sub_page_ios"),
    "streisand": ("sub_page_ios",),
}

_PROTOCOLS: dict[str, str] = {
    "vless": "VLESS",
    "vmess": "VMess",
    "trojan": "Trojan",
    "ss": "Shadowsocks",
    "ssr": "ShadowsocksR",
    "hysteria": "Hysteria",
    "hysteria2": "Hysteria2",
    "hy2": "Hysteria2",
    "tuic": "TUIC",
    "wg": "WireGuard",
    "wireguard": "WireGuard",
    "socks5": "SOCKS5",
    "socks": "SOCKS",
    "http": "HTTP",
    "https": "HTTPS",
    "snell": "Snell",
    "juicity": "Juicity",
    "anytls": "AnyTLS",
}

CHIPS: dict[ServiceStatus, str] = {
    ServiceStatus.ACTIVE: "good",
    ServiceStatus.LIMITED: "warn",
    ServiceStatus.EXPIRED: "bad",
    ServiceStatus.DISABLED: "bad",
}

# ---------------------------------------------------------------------------
# Legacy assets: the guest purchase pages (/buy) still call these two.
# ---------------------------------------------------------------------------

PAGE_CSS = (_FONT_DIR.parent / "subscription" / "page.css").read_text(encoding="utf-8")

PAGE_JS = (_FONT_DIR.parent / "subscription" / "page.js").read_text(encoding="utf-8")

# ---------------------------------------------------------------------------
# The subscription page assets.
# ---------------------------------------------------------------------------

SUB_CSS = (_FONT_DIR.parent / "subscription" / "sub.css").read_text(encoding="utf-8")

SUB_JS = (_FONT_DIR.parent / "subscription" / "sub.js").read_text(encoding="utf-8")


@router.get("/s/_/page.css", include_in_schema=False)
async def page_css() -> Response:
    return Response(PAGE_CSS, media_type="text/css", headers={"Cache-Control": "public, max-age=86400"})


@router.get("/s/_/page.js", include_in_schema=False)
async def page_js() -> Response:
    return Response(
        PAGE_JS, media_type="application/javascript", headers={"Cache-Control": "public, max-age=86400"}
    )


@router.get("/s/_/sub.css", include_in_schema=False)
async def sub_css() -> Response:
    return Response(SUB_CSS, media_type="text/css", headers={"Cache-Control": "public, max-age=86400"})


@router.get("/s/_/sub.js", include_in_schema=False)
async def sub_js() -> Response:
    return Response(
        SUB_JS, media_type="application/javascript", headers={"Cache-Control": "public, max-age=86400"}
    )


@router.get(domains.MARK_PATH, include_in_schema=False)
async def domain_mark(request: Request) -> Response:
    """This install's mark for the host asked for: the domain check reads it (ClockBot parity B4)."""
    host = (request.headers.get("host") or "").split(":")[0].lower().rstrip(".")
    return Response(domains.marker(host), media_type="text/plain", headers={"Cache-Control": "no-store"})


@router.get("/s/_/{font}", include_in_schema=False)
async def font_file(font: str) -> Response:
    info = _FONT_FILES.get(font)
    if info is None:
        return _not_found()
    data = _fonts.get(font)
    if data is None:
        try:
            data = (_FONT_DIR / info[0]).read_bytes()
        except OSError:
            return _not_found()
        _fonts[font] = data
    return Response(
        data, media_type=info[1], headers={"Cache-Control": "public, max-age=31536000, immutable"}
    )


def _not_found() -> Response:
    return Response("not found", status_code=404, media_type="text/plain")


async def _resolve(db: DB, token: str) -> tuple[Service, Shop, Panel] | None:
    service = await db.scalar(select(Service).where(Service.sub_token == token))
    if service is None or service.status == ServiceStatus.DELETED:
        return None
    shop = await db.get(Shop, service.shop_id)
    panel = await db.get(Panel, service.panel_id)
    if shop is None or panel is None:
        return None
    return service, shop, panel


def _link(service: Service, request: Request, cfg: dict[str, Any] | None = None) -> str:
    return (
        subscription.branded_url(service, cfg) or f"{str(request.base_url).rstrip('/')}/s/{service.sub_token}"
    )


async def _links(panel: Panel, service: Service) -> list[str]:
    try:
        return await (await driver_for(panel)).fetch_links(service.subscription_url)
    except PanelError:
        return []


@router.get("/s/{token}", include_in_schema=False)
async def subscription_endpoint(token: str, request: Request, db: DB) -> Response:
    if not subscription.TOKEN_RE.match(token):
        return _not_found()
    allowed, _ = await kv.hit(f"sub:{token}", RATE_LIMIT, RATE_WINDOW)
    if not allowed:
        return Response("slow down", status_code=429, media_type="text/plain", headers={"Retry-After": "60"})
    found = await _resolve(db, token)
    if found is None:
        return _not_found()
    service, shop, panel = found
    if panel.national_mode:
        return Response(
            "National-network mode: use the replacement configuration in the bot.",
            status_code=503,
            media_type="text/plain",
            headers={"Cache-Control": "no-store", "Retry-After": "300"},
        )
    fmt = request.query_params.get("format")
    if fmt is not None and fmt not in formats_of(panel.kind):
        return _not_found()  # a format this panel cannot serve (F-32)
    if (
        fmt is None
        and request.query_params.get("download") != "1"
        and subscription.wants_page(request.headers.get("user-agent", ""), request.headers.get("accept", ""))
    ):
        return await _page(db, request, service, shop, panel)
    try:
        driver = await driver_for(panel)
        # A named format is the customer's choice (F-32); otherwise the panel reads the User-Agent.
        source = driver.format_url(service.subscription_url, fmt) if fmt else service.subscription_url
        body = await driver.fetch_subscription(source, request.headers.get("user-agent") or "v2rayNG/1.8.0")
    except PanelError:
        body = None
    if body is None:
        return Response("subscription unavailable", status_code=502, media_type="text/plain")
    # Which app imported it, for the customer's own view (F-11); throttled, committed by DB.
    subscription.client_seen(service, subscription.client_app(request.headers.get("user-agent")), utcnow())
    headers = dict(body.headers)
    headers["profile-title"] = subscription.profile_title(shop.title or "PauruBot")
    headers.setdefault("profile-update-interval", "12")
    headers["Cache-Control"] = "no-store"
    return Response(body.content, media_type=body.content_type.split(";")[0] or "text/plain", headers=headers)


@router.get("/s/{token}/qr.png", include_in_schema=False)
async def subscription_qr(token: str, request: Request, db: DB) -> Response:
    """One QR per request: no params for the subscription link, ?i=<n> for config n."""
    if not subscription.TOKEN_RE.match(token):
        return _not_found()
    allowed, _ = await kv.hit(f"sub:{token}", RATE_LIMIT, RATE_WINDOW)
    if not allowed:
        return Response("slow down", status_code=429, media_type="text/plain", headers={"Retry-After": "60"})
    found = await _resolve(db, token)
    if found is None:
        return _not_found()
    service, _, panel = found
    item: str = _link(service, request, await shop_settings.load(db, service.shop_id))
    if "i" in request.query_params:
        try:
            index = int(request.query_params.get("i", ""))
        except ValueError:
            return _not_found()
        if index >= 0:
            rows = await _links(panel, service)
            if index >= len(rows) or not _is_config(rows[index]):
                return _not_found()
            item = rows[index]
    png = qr_png(item)
    if png is None:
        return _not_found()
    return Response(png, media_type="image/png", headers=NO_STORE)


# ---------------------------------------------------------------------------
# Data helpers
# ---------------------------------------------------------------------------


def _is_config(item: str) -> bool:
    if not ALLOWED_SCHEMES.match(item):
        return False
    return item.split(":", 1)[0].lower() not in BLOCKED_SCHEMES


def _usage(service: Service) -> tuple[int, str, str, str]:
    """(percent, used text, total text, left text); total/left stay empty when unlimited."""
    if service.data_limit:
        percent = min(100, int(service.used_bytes * 100 / service.data_limit))
        used, total = size(service.used_bytes), size(service.data_limit)
        left = size(max(0, service.data_limit - service.used_bytes))
    else:
        percent, used, total, left = 0, size(service.used_bytes), "", ""
    return percent, used, total, left


def _expiry(t: Texts, service: Service) -> tuple[str, int | None]:
    if service.expire_at is None:
        text = t("sub_page_on_hold") if service.status == ServiceStatus.ON_HOLD else t("unlimited")
        return text, None
    return jdate(service.expire_at), max(0, days_left(service.expire_at) or 0)


# ---------------------------------------------------------------------------
# Markup builders (no inline styles anywhere: the CSP forbids them)
# ---------------------------------------------------------------------------

LOGO = (
    '<svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="2" '
    'stroke-linejoin="round"><path d="M12 2.5 4 6v6c0 4.5 3.2 8 8 9.5 4.8-1.5 8-5 8-9.5V6l-8-3.5Z"/>'
    '<path d="m12.8 7-3.3 5h3l-.8 5 3.3-5h-3Z" fill="#fff"/></svg>'
)

SHEET = (
    '<div class="sheet" id="sh" role="dialog" aria-modal="true" aria-hidden="true"><div class="pn">'
    '<h3 id="sht"></h3><div class="qr"><img id="qr2" alt=""></div><p id="shp"></p>'
    '<button type="button" class="btn" id="shx">{close}</button></div></div>'
)

NAV = (
    '<nav class="nav"><a href="#home" class="on"><span data-i="home"></span>{home}</a>'
    '<a href="#configs"><span data-i="globe"></span>{configs}</a>'
    '<a href="#share"><span data-i="qr"></span>{share}</a>'
    '<a href="#apps"><span data-i="app"></span>{apps}</a></nav>'
)


def _tile(icon: str, label: str, number: str, unit: str, value: str) -> str:
    """A stat tile: counts up when the value is a plain number, plain text otherwise."""
    head = f'<span data-n="{escape(number)}">0</span>' if number else f"<span>{escape(value)}</span>"
    tail = f"<u>{escape(unit)}</u>" if number and unit else ""
    return (
        f'<div class="card tile"><div class="ic" data-i="{icon}"></div>'
        f"<small>{escape(label)}</small>"
        f'<div class="v">{head}{tail}</div></div>'
    )


def _hero(t: Texts, service: Service, shop: Shop) -> str:
    name = escape(str(service.label or service.panel_username))
    token = escape(service.sub_token or "")
    letter = escape((shop.title or "PauruBot")[0].upper())
    # status_* keys lead with an emoji glyph; this page draws its own dot.
    status = re.sub(r"^[^\w\u0600-\u06FF]+", "", t(f"status_{service.status.value}"))
    tone = CHIPS.get(service.status, "mut")
    return (
        '<div class="card hero full"><div class="id">'
        f'<div class="av">{letter}</div><div><b>{name}</b><small>{token}</small></div></div>'
        f'<span class="chip {tone}"><span class="dot"></span>{escape(status)}</span>'
        '<canvas id="wv"></canvas></div>'
    )


def _ring(t: Texts, service: Service) -> str:
    percent, used, total, left = _usage(service)
    expiry, _days = _expiry(t, service)
    # LTR values sit inside RTL lines: each value gets its own <bdi> so "4.2 GB"
    # keeps its order; the connecting words come from the locale text.
    used_box, total_box = f"<bdi>{escape(used)}</bdi>", f"<bdi>{escape(total)}</bdi>"
    if total:
        first = (
            escape(t("sub_page_used_of", used="\u0001", total="\u0002"))
            .replace("\u0001", used_box)
            .replace("\u0002", total_box)
        )
        second = f"<bdi>{escape(left)}</bdi>"
    else:
        first = used_box
        second = escape(t("unlimited"))
    lines = (
        f"<strong>{escape(t('sub_page_volume'))}: {first}</strong>"
        f"<br>{escape(t('sub_page_remaining'))}: {second}"
        f"<br>{escape(t('sub_page_expiry'))}: {escape(expiry)}"
    )
    return (
        '<div class="card full"><div class="ringrow"><div class="ring"><span class="rot"></span>'
        '<svg viewBox="0 0 116 116" aria-hidden="true"><circle class="t" cx="58" cy="58" r="50"/>'
        f'<circle class="p" id="rp" cx="58" cy="58" r="50" data-p="{percent}"/></svg>'
        f'<b><span data-n="{percent}">0</span>%</b></div>'
        f"<p>{lines}</p></div></div>"
    )


def _initial(t: Texts, shop: Shop, service: Service) -> str:
    """The home page body: hero, two stat tiles and the usage ring."""
    _expiry_text, days = _expiry(t, service)
    _percent, _used, total, _left = _usage(service)
    if total:
        head, _sep, unit = total.partition(" ")
        volume_tile = (
            _tile("db", t("sub_page_total_volume"), head, unit, total)
            if head.isdigit()
            else _tile("db", t("sub_page_total_volume"), "", "", total)
        )
    else:
        volume_tile = _tile("db", t("sub_page_total_volume"), "", "", t("unlimited"))
    days_tile = (
        _tile("cal", t("sub_page_days_left"), str(days), t("sub_page_unit_days"), "")
        if days is not None
        else _tile("cal", t("sub_page_days_left"), "", "", "-")
    )
    return (
        '<section class="page on" id="home">'
        + _hero(t, service, shop)
        + volume_tile
        + days_tile
        + _ring(t, service)
        + "</section>"
    )


def _acts(uid: str, msg: str, index: str, title: str, note: str, t: Texts) -> str:
    copy_btn = (
        f'<button type="button" class="sb" data-u="{escape(uid)}" data-m="{escape(msg)}" '
        f'aria-label="{escape(t("sub_page_btn_copy"))}"><span data-i="copy"></span></button>'
        if uid
        else ""
    )
    return (
        '<div class="ac">'
        + copy_btn
        + f'<button type="button" class="sb" data-qr="{escape(index)}" data-t="{escape(title)}" '
        + f'data-p="{escape(note)}" aria-label="QR"><span data-i="qr"></span></button></div>'
    )


def _rows(t: Texts, link: str, raw: list[str]) -> str:
    """The configs list: panel notices first, the link row, copy-all, then one row per config."""
    uris = [item for item in raw if _is_config(item)]
    parts = [
        f'<div class="it n" data-q="{escape(item.lower())}">'
        '<div class="ib2" data-i="info"></div><div class="tx"><b>' + escape(item) + "</b></div></div>"
        for item in raw
        if not _is_config(item)
    ]
    parts.append(
        '<div class="it g"><div class="ib2" data-i="link"></div><div class="tx"><b>'
        f"{escape(t('sub_page_link_row'))}</b><span>{escape(link)}</span></div>"
        + _acts(link, t("sub_page_t_link"), "-1", t("sub_page_link_row"), t("sub_page_sheet_p_link"), t)
        + "</div>"
    )
    if uris:
        parts.append(
            '<div class="it y"><div class="ib2" data-i="layers"></div><div class="tx"><b>'
            f"{escape(t('sub_page_all_row'))}</b><span>"
            f"{escape(t('sub_page_items', count=len(uris)))}</span></div>"
            '<div class="ac"><button type="button" class="sb" data-all="'
            + escape(chr(10).join(uris))
            + f'" data-m="{escape(t("sub_page_t_all"))}" aria-label="{escape(t("sub_page_btn_copy"))}">'
            '<span data-i="copy"></span></button></div></div>'
        )
    if not raw:
        parts.append(f'<p class="cnt">{escape(t("sub_page_no_links"))}</p>')
    for index, item in enumerate(raw):
        if _is_config(item):
            scheme = item.split(":", 1)[0].lower()
            proto = _PROTOCOLS.get(scheme, scheme.upper())
            head = item.partition("://")[2].partition("#")[0]
            meta = f"{proto} · {scheme}://{head}" if head else proto
            title: str = t("sub_page_config_n", n=index + 1)
            if "#" in item:
                remark = unquote(item.rsplit("#", 1)[1]).strip()
                title = remark or title
            parts.append(
                f'<div class="it" data-q="{escape(title.lower())}">'
                '<div class="ib2" data-i="globe"></div><div class="tx"><b>'
                + escape(title)
                + "</b><span>"
                + escape(meta)
                + "</span></div>"
                + _acts(item, t("sub_page_t_one"), str(index), title, t("sub_page_sheet_p_one"), t)
                + "</div>"
            )
    return "".join(parts)


def _formats(t: Texts, link: str, formats: list[str]) -> str:
    """The same subscription in other client formats, one copy button each (F-32)."""
    if not formats:
        return ""
    joiner = "&" if "?" in link else "?"
    rows = "".join(
        f'<button type="button" class="btn" data-u="{escape(f"{link}{joiner}format={fmt}")}"'
        f' data-m="{escape(t("sub_page_t_link"))}">{escape(t(f"sub_format_{fmt}"))}</button>'
        for fmt in formats
    )
    return (
        f'<div class="fmt" id="fmt"><h3>{escape(t("sub_page_formats"))}</h3>'
        f'<p>{escape(t("sub_page_formats_hint"))}</p><div class="btns">{rows}</div></div>'
    )


def _share(t: Texts, link: str, formats: list[str] | None = None) -> str:
    qr = qr_base64(link)
    image = f'<img id="qr" src="data:image/png;base64,{qr}" alt="{escape(t("qr_caption"))}">' if qr else ""
    return (
        '<section class="page" id="share"><div class="card full"><div class="share">'
        f'<h2>{escape(t("sub_page_share_title"))}</h2><div class="qr">{image}</div>'
        f'<div class="lnk" id="lnk">{escape(link)}</div>'
        '<div class="btns">'
        f'<button type="button" class="btn pr" id="cp" data-m="{escape(t("sub_page_t_link"))}">'
        f"{escape(t('sub_page_copy'))}</button>"
        f'<button type="button" class="btn" id="dl">{escape(t("sub_page_download_qr"))}</button>'
        f"</div>{_formats(t, link, formats or [])}</div></div></section>"
    )


def _apps(t: Texts, link: str, cfg: dict[str, Any], title: str, support: str, chevron: str) -> str:
    piles = []
    for i, app in enumerate(subscription.app_buttons(cfg, link, title)):
        name = str(app.get("name") or "")
        letter = escape(name[:1].upper() or "?")
        small = ""
        keys = APP_PLATFORMS.get(name.strip().lower())
        if keys:
            small = f"<small>{escape(' · '.join(t(key) for key in keys))}</small>"
        piles.append(
            f'<a class="app" href="{escape(app["url"])}">'
            f'<span class="ai p{i % 6 + 1}">{letter}</span>'
            f"<span><b>{escape(name)}</b>{small}</span>"
            f'<span class="go">{chevron}</span></a>'
        )
    steps = [escape(step.strip()) for step in t("sub_page_steps").split("|") if step.strip()][:6]
    guide = "".join(f"<li>{step}</li>" for step in steps)
    help_link = (
        f'<a class="sup" href="https://t.me/{escape(support)}">{escape(t("sub_page_support"))}</a>'
        if support
        else ""
    )
    return (
        '<section class="page" id="apps">'
        f'<div class="apps full">{"".join(piles)}</div>'
        '<div class="card full">'
        f'<h2>{escape(t("sub_page_guide"))}</h2><ol class="steps">{guide}</ol>{help_link}</div></section>'
    )


def _configs_page(t: Texts, link: str, raw: list[str]) -> str:
    return (
        '<section class="page" id="configs">'
        '<input class="search full" id="sq" type="search" autocomplete="off" '
        f'placeholder="{escape(t("sub_page_search"))}">'
        f'<div class="card full list" id="lst">{_rows(t, link, raw)}</div></section>'
    )


def _special_access(t: Texts, service: Service, kind: str, link: str, rows: list[str]) -> str:
    """The access card for WireGuard (QR + download) and login/account panels."""
    if kind == "wireguard":
        row = next((item for item in rows if _is_config(item)), rows[0] if rows else "")
        if not row:
            return f'<div class="card full"><p class="status">{escape(t("wireguard_unavailable"))}</p></div>'
        qr = qr_base64(row)
        image = (
            f'<div class="qr"><img src="data:image/png;base64,{qr}" alt="{escape(t("qr_caption"))}"></div>'
            if qr
            else ""
        )
        return (
            f'<div class="card full share">{image}'
            f'<a class="btn pr" href="{escape(link)}?download=1">{escape(t("sub_page_download_conf"))}</a></div>'
        )
    password = escape(str((service.panel_data or {}).get("password") or "-"))
    return (
        '<div class="card full">'
        '<div class="it"><div class="ib2" data-i="user"></div><div class="tx"><b>'
        + escape(t("sub_page_username"))
        + "</b><span>"
        + escape(service.panel_username)
        + '</span></div></div><div class="it"><div class="ib2" data-i="key"></div><div class="tx"><b>'
        + escape(t("sub_page_password"))
        + "</b><span>"
        + password
        + "</span></div></div></div>"
    )


def _document(t: Texts, title: str, heading: str, tag: str, pages: str, nav: str = "") -> str:
    """The shared frame: background, header, pages, nav, sheet, toast."""
    sheet = SHEET.replace("{close}", escape(t("sub_page_close"))) if nav else ""
    direction = "rtl" if t.locale == "fa" else "ltr"
    head = (
        '<meta charset="utf-8">'
        '<meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">'
        '<meta name="robots" content="noindex">'
        f"<title>{escape(title)}</title>"
        '<meta name="theme-color" media="(prefers-color-scheme:light)" content="#eceaff">'
        '<meta name="theme-color" media="(prefers-color-scheme:dark)" content="#07081c">'
        '<link rel="stylesheet" href="/s/_/sub.css">'
    )
    deco = (
        '<div class="bg"><i></i><i></i></div><canvas id="fx"></canvas>'
        '<svg id="defs" width="0" height="0" aria-hidden="true"><defs>'
        '<linearGradient id="g" x1="0" y1="0" x2="1" y2="1">'
        '<stop offset="0" stop-color="#8d74ff"/><stop offset="1" stop-color="#33d4ff"/>'
        "</linearGradient></defs></svg>"
    )
    header = (
        '<header class="top"><div class="logo">'
        + LOGO
        + '</div><h1 id="ttl">'
        + escape(heading)
        + "<small>"
        + escape(tag)
        + "</small></h1>"
        + '<button type="button" class="ib" id="th" aria-label="'
        + escape(t("sub_page_toggle_theme"))
        + '">◐</button></header>'
    )
    return (
        "<!doctype html>\n"
        f'<html lang="{escape(t.locale)}" dir="{direction}">\n'
        f"<head>{head}</head>\n"
        f"<body>\n{deco}\n"
        f'<div class="wrap">{header}{pages}</div>\n'
        f"{nav}{sheet}"
        '<div class="toast" id="ts" role="status"></div>\n'
        '<script src="/s/_/sub.js"></script>\n</body>\n</html>'
    )


async def _page(db: DB, request: Request, service: Service, shop: Shop, panel: Panel) -> Response:
    customer = await db.get(Customer, service.customer_id)
    t = await texts_for(db, shop.id, (customer.locale if customer else None) or shop.default_locale)
    cfg = await shop_settings.load(db, shop.id)
    link = _link(service, request, cfg)
    title = shop.title or "PauruBot"
    tag = t("sub_page_tag")
    chevron = "‹" if t.locale == "fa" else "›"
    kind = delivery_of(panel.kind)
    if kind != "subscription":
        rows = await _links(panel, service) if kind == "wireguard" else []
        access = _special_access(t, service, kind, link, rows)
        pages = _initial(t, shop, service) + access
        return HTMLResponse(_document(t, title, title, tag, pages), headers=NO_STORE)
    nav_items = (
        NAV.replace("{home}", escape(t("sub_page_tab_home")))
        .replace("{configs}", escape(t("sub_page_tab_configs")))
        .replace("{share}", escape(t("sub_page_tab_share")))
        .replace("{apps}", escape(t("sub_page_tab_apps")))
    )
    rows = await _links(panel, service)
    pages = (
        _initial(t, shop, service)
        + _configs_page(t, link, rows)
        + _share(t, link, formats_of(panel.kind))
        + _apps(
            t,
            link,
            cfg,
            title,
            str(cfg.get("support_username") or "").lstrip("@"),
            chevron,
        )
    )
    return HTMLResponse(
        _document(t, title, t("sub_page_tab_home"), tag, pages, nav=nav_items), headers=NO_STORE
    )
