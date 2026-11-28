"""JovadPanel driver: API-key authenticated VPN panel with channel & device limits."""

from __future__ import annotations

from datetime import UTC, datetime
from typing import Any

from paurubot.panels.base import (
    GB,
    UNSET,
    PanelDriver,
    PanelError,
    PanelHealth,
    PanelNotFound,
    PanelOption,
    PanelRef,
    PanelUser,
    UserSpec,
    as_dict,
    number,
    parse_expire,
    seg,
)

DEFAULT_CHANNELS = ("vless", "vmess", "trojan", "ss")


def _channels(value: Any) -> list[str]:
    if isinstance(value, str):
        raw = [part.strip().lower() for part in value.split(",") if part.strip()]
    elif isinstance(value, list):
        raw = [str(part).strip().lower() for part in value if str(part).strip()]
    else:
        raw = []
    return list(dict.fromkeys(raw)) or list(DEFAULT_CHANNELS)


class JovadPanelDriver(PanelDriver):
    """Driver for JovadPanel REST API (API key auth, channels & device limits)."""

    kind = "jovadpanel"
    supports_webhooks = False

    def _headers(self) -> dict[str, str]:
        token = str(self.options.get("api_token") or self.password or "").strip()
        return {
            "Accept": "application/json",
            "Content-Type": "application/json",
            "Authorization": f"Bearer {token}",
            "X-API-Key": token,
        }

    async def call(self, method: str, path: str, **kwargs: Any) -> Any:
        resp = await self.http.request(method, path, headers=self._headers(), **kwargs)
        if resp.status_code in (401, 403):
            raise PanelError("JovadPanel API key rejected", resp.status_code)
        if resp.status_code == 404:
            raise PanelNotFound(f"{method} {path} not found", 404)
        if resp.status_code >= 400:
            raise PanelError(f"{method} {path} failed", resp.status_code, resp.text[:300])
        if not resp.content:
            return None
        try:
            return resp.json()
        except ValueError:
            return resp.text

    def _unwrap(self, data: Any) -> dict[str, Any]:
        for key in ("data", "user", "subscription", "result"):
            if isinstance(data, dict) and isinstance(data.get(key), dict):
                data = data[key]
        return as_dict(data)

    def parse_user(self, raw: dict[str, Any]) -> PanelUser:
        data = self._unwrap(raw)
        used = int(number(data, "used_bytes", "used_traffic", "usage_bytes") or 0)
        if not used and number(data, "used_gb") is not None:
            used = int(float(number(data, "used_gb") or 0) * GB)
        limit = int(number(data, "data_limit", "limit_bytes", "traffic_limit") or 0)
        if not limit and number(data, "limit_gb") is not None:
            limit = int(float(number(data, "limit_gb") or 0) * GB)
        expire = parse_expire(data.get("expire_at") or data.get("expires_at") or data.get("expire"))
        status = str(data.get("status") or "active").strip().lower()
        if data.get("disabled") is True or data.get("is_active") is False:
            status = "disabled"
        sub = data.get("subscription_url") or data.get("sub_url") or data.get("link")
        links_raw = data.get("links") or data.get("configs") or []
        links = [str(item) for item in links_raw if isinstance(item, str) and item.strip()]
        return PanelUser(
            username=str(data.get("username") or data.get("name") or ""),
            status=status,
            used_bytes=used,
            data_limit=limit,
            expire_at=expire,
            subscription_url=self.absolute_url(str(sub)) if sub else None,
            links=links,
            data=data,
            note=str(data.get("note") or ""),
            usage_known=any(key in data for key in ("used_bytes", "used_traffic", "usage_bytes", "used_gb")),
        )

    async def health_check(self) -> PanelHealth:
        try:
            data = self._unwrap(await self.call("GET", "/api/v1/system"))
        except PanelError as exc:
            return PanelHealth(False, str(exc))
        users = number(data, "total_users", "users", "active_users")
        version = str(data.get("version") or "") or None
        return PanelHealth(True, "ok", users=int(users) if users is not None else None, version=version)

    async def list_options(self) -> list[PanelOption]:
        return [
            PanelOption(id=channel, title=channel.upper())
            for channel in _channels(self.options.get("jovad_channels"))
        ]

    async def create_user(self, spec: UserSpec) -> PanelUser:
        opts = {**self.options, **(spec.options or {})}
        devices = int(opts.get("jovad_devices") or opts.get("hwid_limit") or spec.ip_limit or 0)
        channels = _channels(opts.get("jovad_channels"))
        payload: dict[str, Any] = {
            "username": spec.username,
            "data_limit": int(spec.data_limit or 0),
            "limit_gb": round((spec.data_limit or 0) / GB, 4) if spec.data_limit else 0,
            "channels": channels,
            "note": spec.note,
        }
        if devices > 0:
            payload["max_devices"] = devices
        if spec.expire_at is not None:
            payload["expire_at"] = spec.expire_at.astimezone(UTC).isoformat()
            payload["expire"] = int(spec.expire_at.timestamp())
        elif spec.on_hold_days:
            payload["on_hold_days"] = int(spec.on_hold_days)
        data = await self.call("POST", "/api/v1/users", json=payload)
        user = self.parse_user(as_dict(data))
        if not user.username:
            user.username = spec.username
        return user

    async def get_user(self, ref: PanelRef) -> PanelUser | None:
        try:
            data = await self.call("GET", f"/api/v1/users/{seg(ref.username)}")
        except PanelNotFound:
            return None
        user = self.parse_user(as_dict(data))
        return user if user.username else None

    async def update_user(
        self,
        ref: PanelRef,
        *,
        expire_at: datetime | None = UNSET,
        data_limit: int | None = None,
        enabled: bool | None = None,
    ) -> PanelUser:
        payload: dict[str, Any] = {}
        if expire_at is not UNSET:
            if expire_at is None:
                payload["expire_at"] = None
                payload["expire"] = 0
            else:
                payload["expire_at"] = expire_at.astimezone(UTC).isoformat()
                payload["expire"] = int(expire_at.timestamp())
        if data_limit is not None:
            payload["data_limit"] = int(data_limit)
            payload["limit_gb"] = round(int(data_limit) / GB, 4) if data_limit else 0
        if enabled is not None:
            payload["status"] = "active" if enabled else "disabled"
            payload["is_active"] = bool(enabled)
        data = await self.call("PATCH", f"/api/v1/users/{seg(ref.username)}", json=payload)
        return self.parse_user(as_dict(data))

    async def reset_usage(self, ref: PanelRef) -> None:
        await self.call("POST", f"/api/v1/users/{seg(ref.username)}/reset")

    async def delete_user(self, ref: PanelRef) -> None:
        try:
            await self.call("DELETE", f"/api/v1/users/{seg(ref.username)}")
        except PanelNotFound:
            return

    async def revoke_subscription(self, ref: PanelRef) -> PanelUser:
        data = await self.call("POST", f"/api/v1/users/{seg(ref.username)}/revoke")
        return self.parse_user(as_dict(data))

    async def list_users(self, offset: int = 0, limit: int = 100) -> tuple[list[PanelUser], int | None]:
        data = await self.call("GET", "/api/v1/users", params={"offset": offset, "limit": limit})
        if isinstance(data, list):
            rows: list[Any] = data
            total: int | None = None
        else:
            body = as_dict(data)
            rows = body.get("users") or body.get("items") or body.get("data") or []
            if not isinstance(rows, list):
                rows = []
            found = number(body, "total", "total_users", "count")
            total = int(found) if found is not None else None
        return [self.parse_user(as_dict(row)) for row in rows if isinstance(row, dict)], total
