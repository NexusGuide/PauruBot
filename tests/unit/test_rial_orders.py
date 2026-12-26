import json

import httpx
import pytest

from paurubot.config import get_settings
from paurubot.db.models import Payment
from paurubot.payments.base import PaymentError
from paurubot.payments.providers import gateways as gw

BBC = {"bbc_enabled": True, "bbc_api_key": "test-key"}
ORDER = {
    "order_id": "42",
    "merchant_order_id": "7",
    "status": "pending",
    "payment_token": "example-token",
    "base_amount": 100000,
    "unique_amount": 100123,
    "payment_url": "https://bezanbecard.ir/pay/42",
}


@pytest.fixture(autouse=True)
def public(monkeypatch):
    monkeypatch.setattr(get_settings(), "public_url", "https://bot.example.org")


def payment():
    return Payment(
        id=7,
        shop_id=1,
        amount=10000,
        provider_amount=100123,
        provider_currency="IRR",
        provider_ref="example-token",
    )


async def test_create():
    def reply(req):
        assert req.headers["Idempotency-Key"] == "bbc-1-7"
        data = json.loads(req.content)
        assert data["amount"] == 100000 and data["callback_url"].endswith("/bbc?pid=7")
        return httpx.Response(201, json=ORDER)

    provider = gw.BezanBeCard(httpx.MockTransport(reply))
    assert not await provider.enabled({})
    assert (await provider.create(payment(), BBC)).provider_amount == 100123
    with pytest.raises(PaymentError):
        await provider.create(Payment(amount=999), BBC)


@pytest.mark.parametrize(
    "change",
    [
        {},
        {"merchant_order_id": "8"},
        {"unique_amount": 100124},
        {"base_amount": 101000},
        {"payment_token": "another-token"},
        {"status": "pending"},
    ],
)
async def test_read_order(change):
    def reply(req):
        assert req.method == "GET" and req.url.path.endswith("/example-token")
        return httpx.Response(200, json={**ORDER, "status": "paid", **change})

    result = await gw.BezanBeCard(httpx.MockTransport(reply)).verify(payment(), BBC, {"status": "paid"})
    assert result.paid == (not change)
    assert result.amount == (None if change else 10000)


def test_dispute_is_visible_but_cannot_be_credited():
    from paurubot.db.models import PaymentStatus
    from paurubot.payments import engine

    row = Payment(provider="bbc", status=PaymentStatus.DISPUTED, failure_reason="rial_order_mismatch")
    assert engine.awaiting_review(row)
    assert not engine.manually_reviewable(row)


async def test_bbc_registration():
    from paurubot.core.child_features import ONLINE_GATEWAY_SETTINGS
    from paurubot.payments import engine

    assert engine.provider("bbc") is gw.GATEWAYS["bbc"]
    assert "bbc_enabled" in ONLINE_GATEWAY_SETTINGS
    assert not await engine.provider("bbc").enabled({})


def test_bbc_admin_labels():
    from paurubot.i18n import catalog

    for lang in ("fa", "en"):
        assert catalog(lang)["adm_cfg_group_bbc"] and catalog(lang)["adm_f_gateway_bbc"]


CP = {
    "cardpay_enabled": True,
    "cardpay_url": "https://pay.example.org/shop",
    "cardpay_api_key": "test-key",
    "cardpay_secret": "test-secret",
    "cardpay_bank_card_id": "13",
}
REMOTE = {
    "payment_id": "PAY_12345678",
    "payment_url": "https://pay.example.org/order",
    "original_amount": 100000,
    "payable_amount": 100123,
    "status": "pending",
    "currency": "IRR",
}


async def test_cardpay_request():
    import hashlib
    import hmac

    def reply(req):
        assert req.url.path == "/shop/api/v1/payments"
        assert json.loads(req.content)["bank_card_id"] == 13
        h = req.headers
        expected = f"POST\n/api/v1/payments\n\n{hashlib.sha256(req.content).hexdigest()}\n{h['X-CardPay-Timestamp']}\n{h['X-CardPay-Nonce']}"
        assert h["X-CardPay-Signature"] == hmac.digest(b"test-secret", expected.encode(), "sha256").hex()
        assert h["Idempotency-Key"] == "cardpay-1-7"
        return httpx.Response(200, json={"success": True, "data": REMOTE})

    provider = gw.CardPay(httpx.MockTransport(reply))
    assert (await provider.create(payment(), CP)).provider_amount == 100123
    assert not await provider.enabled({**CP, "cardpay_bank_card_id": "-1"})
    assert not await provider.enabled({**CP, "cardpay_url": "http://pay.example.org"})


@pytest.mark.parametrize(
    "change",
    [
        {},
        {"payment_id": "PAY_abcdefgh"},
        {"original_amount": 99999},
        {"payable_amount": 100124},
        {"currency": "USD"},
        {"status": "pending"},
    ],
)
async def test_cardpay_verification(change):
    def reply(req):
        assert req.url.path.endswith("/PAY_12345678/verify") and not req.content
        return httpx.Response(200, json={"success": True, "data": {**REMOTE, "status": "paid", **change}})

    row = payment()
    row.provider_ref = REMOTE["payment_id"]
    result = await gw.CardPay(httpx.MockTransport(reply)).verify(row, CP, {"paid": True})
    assert result.paid == (not change)
    assert result.amount == (None if change else row.amount)


async def test_cardpay_registration():
    from paurubot.core.child_features import ONLINE_GATEWAY_SETTINGS
    from paurubot.payments import engine

    assert engine.provider("cardpay") is gw.GATEWAYS["cardpay"]
    assert "cardpay_enabled" in ONLINE_GATEWAY_SETTINGS
    assert not await engine.provider("cardpay").enabled({})


def test_cardpay_admin_labels():
    from paurubot.i18n import catalog

    for lang in ("fa", "en"):
        assert catalog(lang)["adm_cfg_group_cardpay"] and catalog(lang)["adm_f_gateway_cardpay"]


@pytest.mark.parametrize("name", ["bbc", "cardpay"])
@pytest.mark.parametrize("mismatch", [True, False])
async def test_order_settlement(session, monkeypatch, name, mismatch):
    from types import SimpleNamespace

    from sqlalchemy import select

    from paurubot.api.routes.webapp import _payment_view
    from paurubot.core import settings
    from paurubot.ledger.accounts import wallet_balance
    from paurubot.payments import engine
    from tests import factories

    shop = await factories.shop(session)
    buyer = await factories.customer(session, shop)
    cfg = BBC if name == "bbc" else CP
    await settings.set_many(session, shop.id, cfg)
    order_id = ""

    def respond(req):
        nonlocal order_id
        creating = bool(req.content)
        if creating:
            order_id = json.loads(req.content)["merchant_order_id" if name == "bbc" else "external_order_id"]
        exact = 1000123 + int(not creating and mismatch)
        status = "pending" if creating else "paid"
        if name == "bbc":
            return httpx.Response(
                200,
                json={
                    **ORDER,
                    "merchant_order_id": order_id,
                    "status": status,
                    "base_amount": 1000000,
                    "unique_amount": exact,
                },
            )
        return httpx.Response(
            200,
            json={
                "success": True,
                "data": {**REMOTE, "status": status, "original_amount": 1000000, "payable_amount": exact},
            },
        )

    monkeypatch.setattr(engine.provider(name), "_transport", httpx.MockTransport(respond))
    started = await engine.start(session, buyer, name, 100000)
    row = started.payment
    view = await _payment_view(SimpleNamespace(session=session), started)
    assert view["pay_amount_rial"] == 1000123 and "pay_amount" not in view
    assert await engine.verify(session, row.id, {}) == (not mismatch)
    if mismatch:
        assert (
            await session.scalar(select(Payment.id).where(engine.review_filter(), Payment.id == row.id))
            == row.id
        )
        assert not await engine.approve_manual(session, row.id, None)
    else:
        await engine.fulfill_one(session, row.id)
        await engine.fulfill_one(session, row.id)
    assert await wallet_balance(session, shop.id, buyer.id) == (0 if mismatch else 100000)
