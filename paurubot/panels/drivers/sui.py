"""S-UI API v2. Keep client configuration on the panel, never in service metadata."""

import json
import secrets
from datetime import UTC, datetime
from typing import Any
from urllib.parse import quote
from uuid import uuid4

import httpx

from paurubot.panels.base import (
    UNSET,
    PanelDriver,
    PanelError,
    PanelHealth,
    PanelNotFound,
    PanelOption,
    PanelRef,
    PanelUser,
    UserSpec,
    parse_expire,
    usage_counter,
)


class SuiDriver(PanelDriver):
    kind = "sui"
    supports_webhooks = False
    changes = frozenset({"renew", "extra_days", "extra_volume", "gift", "upgrade"})

    async def api(self, path: str, **kw: Any) -> dict[str, Any]:
        token = self.options.get("api_token") or self.password
        if not token:
            raise PanelError("missing S-UI token")
        r = await self.http.request(
            "POST" if path == "save" else "GET", f"/apiv2/{path}", headers={"Token": token}, **kw
        )
        if not r.is_success:
            raise PanelError("S-UI request failed", r.status_code)
        try:
            body = r.json()
        except ValueError as exc:
            raise PanelError("invalid S-UI response") from exc
        if not isinstance(body, dict) or body.get("success") is not True:
            raise PanelError("S-UI operation rejected")
        obj = body.get("obj")
        return obj if isinstance(obj, dict) else {}

    async def clients(self, **kwargs: Any) -> list[dict[str, Any]]:
        data = (await self.api("clients", **kwargs)).get("clients")
        if not isinstance(data, list) or any(
            not isinstance(x, dict) or not x.get("name") or not x.get("id") for x in data
        ):
            raise PanelError("invalid clients")
        return data

    async def raw(self, ref: PanelRef) -> dict[str, Any]:
        found = [x for x in await self.clients() if x["name"] == ref.username]
        if not found:
            raise PanelNotFound("S-UI client missing")
        if len(found) != 1 or str(ref.data.get("id", found[0]["id"])) != str(found[0]["id"]):
            raise PanelError("ambiguous S-UI identity")
        detail = await self.clients(params={"id": found[0]["id"]})
        if len(detail) != 1 or detail[0]["id"] != found[0]["id"] or detail[0]["name"] != ref.username:
            raise PanelError("S-UI client changed")
        return detail[0]

    async def save(self, action: str, data: Any) -> None:
        await self.api("save", data={"object": "clients", "action": action, "data": json.dumps(data)})

    async def health_check(self) -> PanelHealth:
        return PanelHealth(True, "S-UI", users=len(await self.clients()))

    async def list_options(self) -> list[PanelOption]:
        data = await self.api("inbounds")
        return [PanelOption(str(i["id"]), str(i.get("tag") or i["id"])) for i in data.get("inbounds") or []]

    def parse(self, c: dict[str, Any], settings: dict[str, Any]) -> PanelUser:
        name = c["name"]
        up, down = usage_counter(c.get("up")), usage_counter(c.get("down"))
        used = (up or 0) + (down or 0)
        limit = int(c["volume"])
        expire = parse_expire(c["expiry"])
        status = "active" if c["enable"] else "disabled"
        if expire and expire <= datetime.now(UTC):
            status = "expired"
        elif limit and used >= limit:
            status = "limited"
        url = None
        if settings.get("subPort") and settings.get("subPath"):
            base = httpx.URL(self.base_url).copy_with(port=int(settings["subPort"]))
            url = str(
                base.copy_with(path="/" + str(settings["subPath"]).strip("/") + "/" + quote(name, safe=""))
            )
        return PanelUser(
            name,
            status,
            used,
            limit,
            expire,
            url,
            links=[x["uri"] for x in c.get("links") or [] if isinstance(x, dict) and x.get("uri")],
            data={"id": c["id"]},
            usage_known=up is not None and down is not None,
            note=c.get("desc") or "",
        )

    async def get_user(self, ref: PanelRef) -> PanelUser | None:
        try:
            c = await self.raw(ref)
        except PanelNotFound:
            return None
        user = self.parse(c, await self.api("settings"))
        if user.username in await self.online_names():
            user.online_at = datetime.now(UTC)
        return user

    async def online_names(self) -> set[str]:
        try:
            names = (await self.api("onlines")).get("user")
        except PanelError:
            return set()
        return {str(n) for n in names} if isinstance(names, list) else set()

    async def list_users(self, offset: int = 0, limit: int = 100) -> tuple[list[PanelUser], int | None]:
        rows = await self.clients()
        settings = await self.api("settings")
        names = await self.online_names()
        page = [self.parse(c, settings) for c in rows[offset : offset + limit]]
        for user in page:
            if user.username in names:
                user.online_at = datetime.now(UTC)
        return page, len(rows)

    async def create_user(self, spec: UserSpec) -> PanelUser:
        ids = [int(v) for v in spec.options.get("inbounds", self.options.get("inbounds", []))]
        if not ids or min(ids) < 1:
            raise PanelError("select S-UI inbounds")
        name = spec.username
        config: dict[str, Any] = {k: {"name": name, "uuid": str(uuid4())} for k in ("vmess", "vless", "tuic")}
        config["vmess"]["alterId"] = 0
        for k in (
            "mixed",
            "socks",
            "http",
            "naive",
            "trojan",
            "shadowsocks",
            "shadowsocks16",
            "shadowtls",
            "hysteria2",
            "hysteria",
            "tuic",
        ):
            entry = config.setdefault(
                k, {("username" if k in ("mixed", "socks", "http", "naive") else "name"): name}
            )
            entry["auth_str" if k == "hysteria" else "password"] = secrets.token_hex(16)
        await self.save(
            "new",
            dict(
                name=name,
                enable=True,
                config=config,
                inbounds=ids,
                links=[],
                volume=spec.data_limit,
                expiry=int(spec.expire_at.timestamp()) if spec.expire_at else 0,
                desc=spec.note,
            ),
        )
        return self.parse(await self.raw(PanelRef(name)), await self.api("settings"))

    async def update_user(
        self,
        ref: PanelRef,
        *,
        expire_at: datetime | None = UNSET,
        data_limit: int | None = None,
        enabled: bool | None = None,
    ) -> PanelUser:
        c = await self.raw(ref)
        if expire_at is not UNSET:
            c["expiry"] = int(expire_at.timestamp()) if expire_at else 0
        if data_limit is not None:
            c["volume"] = data_limit
        if enabled is not None:
            c["enable"] = enabled
        await self.save("edit", c)
        return self.parse(await self.raw(ref), await self.api("settings"))

    async def reset_usage(self, ref: PanelRef) -> None:
        c = await self.raw(ref)
        c.update(up=0, down=0)
        await self.save("edit", c)

    async def delete_user(self, ref: PanelRef) -> None:
        try:
            c = await self.raw(ref)
        except PanelNotFound:
            return
        await self.save("del", int(c["id"]))

    async def revoke_subscription(self, ref: PanelRef) -> PanelUser:
        raise PanelError("revocation unsupported")
