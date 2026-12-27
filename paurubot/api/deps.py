from __future__ import annotations

from collections.abc import AsyncIterator, Callable, Coroutine
from dataclasses import dataclass, field
from typing import Annotated, Any

from fastapi import Depends, HTTPException, Request
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.audit.log import Actor
from paurubot.auth import rbac, sessions
from paurubot.auth import staff as staff_service
from paurubot.db.models import Shop, Staff
from paurubot.db.session import get_sessionmaker
from paurubot.security.login_guard import client_ip
from paurubot.security.tokens import constant_equals

SESSION_COOKIE = "pb_session"
CSRF_COOKIE = "pb_csrf"
CSRF_HEADER = "x-csrf-token"


async def get_db() -> AsyncIterator[AsyncSession]:
    async with get_sessionmaker()() as session:
        try:
            yield session
            await session.commit()
        except BaseException:
            await session.rollback()
            raise


DB = Annotated[AsyncSession, Depends(get_db)]


def request_ip(request: Request) -> str:
    peer = request.client.host if request.client else None
    return client_ip(peer, request.headers.get("x-forwarded-for"))


@dataclass(slots=True)
class StaffContext:
    staff: Staff
    shop_id: int
    session: sessions.StaffSession
    session_id: str
    ip: str
    permissions: frozenset[str] = field(default_factory=frozenset)
    home_shop_id: int = 0
    acting_shop_id: int | None = None

    @property
    def is_acting(self) -> bool:
        return self.acting_shop_id is not None

    @property
    def scoped(self) -> bool:
        return rbac.is_scoped(self.staff.role)

    @property
    def actor(self) -> Actor:
        return Actor("staff", self.staff.id, self.ip)

    def can(self, permission: str) -> bool:
        return permission in self.permissions


async def _api_key_staff(request: Request, db: AsyncSession, token: str) -> StaffContext:
    resolved = await staff_service.resolve_api_key(db, token)
    if resolved is None:
        raise HTTPException(status_code=401, detail="invalid_api_key")
    staff, key = resolved
    if key.read_only and request.method not in {"GET", "HEAD", "OPTIONS"}:
        raise HTTPException(status_code=403, detail="read_only_key")
    allow_list = await staff_service.reseller_allow_list(db, staff)
    perms = frozenset(rbac.permissions_for(staff.role, allow_list))
    # Keys never manage staff or other keys, whatever the role allows.
    perms = perms - {"staff.manage", "panels.secrets", "backups.manage"}
    session = sessions.StaffSession(
        staff.id, staff.shop_id, staff.session_version, "", 0.0, request_ip(request)
    )
    return StaffContext(
        staff,
        staff.shop_id,
        session,
        f"apikey:{key.id}",
        request_ip(request),
        perms,
        home_shop_id=staff.shop_id,
    )


async def current_staff(request: Request, db: DB) -> StaffContext:
    authorization = request.headers.get("authorization", "")
    if authorization.lower().startswith("bearer "):
        return await _api_key_staff(request, db, authorization[7:].strip())
    session_id = request.cookies.get(SESSION_COOKIE)
    data = await sessions.load(session_id)
    if data is None or session_id is None:
        raise HTTPException(status_code=401, detail="not_authenticated")
    staff = await staff_service.resolve(db, data)
    if staff is None:
        await sessions.destroy(session_id)
        raise HTTPException(status_code=401, detail="session_revoked")
    if request.method not in {"GET", "HEAD", "OPTIONS"}:
        if not constant_equals(request.headers.get(CSRF_HEADER), data.csrf):
            raise HTTPException(status_code=403, detail="csrf_failed")
    allow_list = await staff_service.reseller_allow_list(db, staff)
    perms = frozenset(rbac.permissions_for(staff.role, allow_list))
    effective_shop_id = staff.shop_id
    acting_shop_id: int | None = None
    if data.acting_shop_id is not None and not rbac.is_scoped(staff.role) and "resellers.manage" in perms:
        home_shop = await db.get(Shop, staff.shop_id)
        child_shop = await db.get(Shop, data.acting_shop_id)
        if (
            home_shop is not None
            and home_shop.parent_id is None
            and child_shop is not None
            and child_shop.parent_id == staff.shop_id
        ):
            effective_shop_id = child_shop.id
            acting_shop_id = child_shop.id
            # Strip parent-global/infra permissions while managing a child bot.
            perms = perms - {"backups.manage", "panels.secrets", "staff.manage"}
        else:
            await sessions.set_acting_shop(session_id, None)
    if acting_shop_id is None:
        from paurubot.core import child_features

        own_shop = await db.get(Shop, staff.shop_id)
        if own_shop is not None and own_shop.parent_id is not None:
            eff = await child_features.effective_for_shop(db, own_shop)
            perms = child_features.filter_permissions(perms, eff)
    return StaffContext(
        staff,
        effective_shop_id,
        data,
        session_id,
        request_ip(request),
        perms,
        home_shop_id=staff.shop_id,
        acting_shop_id=acting_shop_id,
    )


CurrentStaff = Annotated[StaffContext, Depends(current_staff)]


def require(permission: str) -> Callable[..., Coroutine[Any, Any, StaffContext]]:
    if permission not in rbac.PERMISSIONS:
        raise ValueError(f"unknown permission {permission}")

    async def checker(ctx: CurrentStaff) -> StaffContext:
        if not ctx.can(permission):
            raise HTTPException(status_code=403, detail="forbidden")
        return ctx

    checker.permission = permission  # type: ignore[attr-defined]  # read by the reference docs
    return checker
