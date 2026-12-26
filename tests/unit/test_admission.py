from paurubot.core import admission
from tests import factories


async def test_first_entry(session):
    shop = await factories.shop(session)
    c = await factories.customer(session, shop)
    assert not admission.gate(c, False, True)
    assert not admission.gate(c, True, False)
    assert admission.gate(c, True, True) == "admission_pending"
    await session.flush()
    assert (await admission.waiting(session, shop.id)) == [c]
    assert not await admission.waiting(session, shop.id + 1)
    token = c.admission["token"]
    assert not await admission.decide(session, shop.id + 1, c.id, token, 1)
    assert not await admission.decide(session, shop.id, c.id, "bad", 1)
    assert await admission.decide(session, shop.id, c.id, token, 1)
    assert await admission.counts(session, shop.id) == {"approved": 1}
    assert not await admission.counts(session, shop.id + 1)
    assert not await admission.decide(session, shop.id, c.id, token, 1)
    assert not admission.gate(c, False, True)


async def test_decline(session):
    shop = await factories.shop(session)
    c = await factories.customer(session, shop)
    admission.gate(c, True, True)
    await session.flush()
    token = c.admission["token"]
    assert await admission.decide(session, shop.id, c.id, token, 1, reason="internal")
    assert admission.gate(c, False, True) == "admission_declined"
    assert not c.is_banned
    assert not await admission.reopen(session, shop.id + 1, c.id)
    assert await admission.reopen(session, shop.id, c.id)
    assert not await admission.decide(session, shop.id, c.id, token, 1)
    assert admission.gate(c, False, True) == "admission_pending"
    assert not admission.gate(c, False, False)


def test_monthly_staff_quota():
    import pytest

    from paurubot.core import settings

    for n in (0, 31):
        with pytest.raises(settings.SettingError):
            settings._check("staff_self_quota", n)


async def test_miniapp_entry_and_approval(session, monkeypatch):
    import pytest
    from fastapi import HTTPException, Request

    from paurubot.api import webapp_auth
    from paurubot.core import settings
    from paurubot.security.tokens import WebAppUser

    shop = await factories.shop(session)
    await settings.set_many(session, shop.id, {"admission_enabled": True})
    user = WebAppUser(7132000456, "Visitor", None, "en", 0, {})
    monkeypatch.setattr(webapp_auth, "validate_init_data", lambda *a, **kw: user)
    request = Request(
        {
            "type": "http",
            "method": "GET",
            "path": "/api/webapp/me",
            "headers": [],
            "client": ("127.0.0.1", 9000),
        }
    )
    for _ in range(2):
        with pytest.raises(HTTPException) as blocked:
            await webapp_auth.webapp_context(request, session)
        assert blocked.value.status_code == 403 and blocked.value.detail == "admission_pending"
    rows = await admission.waiting(session, shop.id)
    assert len(rows) == 1
    c = rows[0]
    assert await admission.decide(session, shop.id, c.id, c.admission["token"], 1)
    assert (await webapp_auth.webapp_context(request, session)).customer.id == c.id
