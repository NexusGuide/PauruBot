"""Per-panel Foxima parity extras: Remnawave, 3x-ui, PasarGuard, Guard, HWID, Symbolic Limit & VIP sub."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any


@dataclass(slots=True, frozen=True)
class PanelExtraConfig:
    remna_server_picker: bool = False
    remna_usage_btn: bool = True
    remna_revoke: bool = False
    xui_api_token: str = ""
    xui_monitor_enabled: bool = False
    inbound_deactive: tuple[str, ...] = ()
    pasarguard_auth_mode: str = "api_key"
    guard_auto_delete_days: int = 0
    guard_auto_renewals: bool = False
    ip_limit_guard: bool = False
    hwid_limit_separate: bool = False
    symbolic_limit_enabled: bool = False
    symbolic_limit_users: int = 0
    subvip_enabled: bool = False
    on_hold_test: bool = False


def parse_panel_extras(
    panel_options: dict[str, Any] | None, shop_overrides: dict[str, Any] | None = None
) -> PanelExtraConfig:
    raw = {**(panel_options or {}), **(shop_overrides or {})}
    deactive_raw = raw.get("inbound_deactive") or []
    if isinstance(deactive_raw, str):
        deactive = tuple(p.strip() for p in deactive_raw.split(",") if p.strip())
    elif isinstance(deactive_raw, list):
        deactive = tuple(str(p).strip() for p in deactive_raw if str(p).strip())
    else:
        deactive = ()
    auth_mode = str(raw.get("pasarguard_auth_mode") or "api_key").strip().lower()
    if auth_mode not in {"api_key", "password"}:
        auth_mode = "api_key"
    return PanelExtraConfig(
        remna_server_picker=bool(raw.get("remna_server_picker", False)),
        remna_usage_btn=bool(raw.get("remna_usage_btn", True)),
        remna_revoke=bool(raw.get("remna_revoke", False)),
        xui_api_token=str(raw.get("xui_api_token") or "").strip(),
        xui_monitor_enabled=bool(raw.get("xui_monitor_enabled", False)),
        inbound_deactive=deactive,
        pasarguard_auth_mode=auth_mode,
        guard_auto_delete_days=max(0, int(raw.get("guard_auto_delete_days") or 0)),
        guard_auto_renewals=bool(raw.get("guard_auto_renewals", False)),
        ip_limit_guard=bool(raw.get("ip_limit_guard", False)),
        hwid_limit_separate=bool(raw.get("hwid_limit_separate", False)),
        symbolic_limit_enabled=bool(raw.get("symbolic_limit_enabled", False)),
        symbolic_limit_users=max(0, int(raw.get("symbolic_limit_users") or 0)),
        subvip_enabled=bool(raw.get("subvip_enabled", False)),
        on_hold_test=bool(raw.get("on_hold_test", False)),
    )


def resolve_limits(
    *,
    plan_ip_limit: int,
    plan_hwid_limit: int | None,
    plan_symbolic_users: int | None,
    extras: PanelExtraConfig,
) -> dict[str, int]:
    """Resolve effective IP limit, separate HWID limit, and customer-visible symbolic limit."""
    effective_ip = max(0, int(plan_ip_limit or 0))
    if extras.hwid_limit_separate and plan_hwid_limit is not None:
        effective_hwid = max(0, int(plan_hwid_limit))
    else:
        effective_hwid = effective_ip
    visible_users = (
        max(0, int(plan_symbolic_users if plan_symbolic_users is not None else extras.symbolic_limit_users))
        if extras.symbolic_limit_enabled
        else effective_ip
    )
    return {
        "ip_limit": effective_ip,
        "hwid_limit": effective_hwid,
        "display_users": visible_users,
    }


def filter_active_inbounds(inbounds: list[dict[str, Any]], extras: PanelExtraConfig) -> list[dict[str, Any]]:
    """Exclude administrator-deactivated inbounds (3x-ui / multi-inbound panels)."""
    if not extras.inbound_deactive:
        return list(inbounds)
    blocked = {item.lower() for item in extras.inbound_deactive}
    out: list[dict[str, Any]] = []
    for row in inbounds:
        ident = str(row.get("id") or row.get("tag") or row.get("remark") or "").strip().lower()
        if ident and ident in blocked:
            continue
        out.append(row)
    return out


def xui_xray_transition(prev_running: bool | None, current_running: bool) -> str | None:
    """Return 'stopped' or 'restored' on 3x-ui Xray health transition, else None."""
    if prev_running is None:
        return "stopped" if not current_running else None
    if prev_running and not current_running:
        return "stopped"
    if not prev_running and current_running:
        return "restored"
    return None
