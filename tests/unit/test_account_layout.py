from datetime import timedelta
from types import SimpleNamespace
from uuid import uuid4

from paurubot.bot import account_layout as layout
from paurubot.bot.callbacks import Nav, Ticket, Wallet
from paurubot.db.base import utcnow
from paurubot.db.models import Payment, PaymentPurpose, PaymentStatus
from paurubot.foxima.ux import ACCOUNT_BUTTON_REGISTRY, normalize_account_layout
from paurubot.i18n import Texts
from tests import factories


def test_layout_normalization() -> None:
    assert set(layout.LABELS) == set(ACCOUNT_BUTTON_REGISTRY)
    raw = [["unknown", {"id": "tickets", "style": "primary"}, "tickets"]]
    rows = normalize_account_layout(raw)
    assert rows == [[{"id": "tickets", "style": "primary"}], [{"id": "back", "style": "none"}]]
    assert normalize_account_layout(rows) == rows
    assert max(map(len, normalize_account_layout([list(ACCOUNT_BUTTON_REGISTRY)]))) <= 8


async def test_owned_payments_and_conditional_buttons(session, monkeypatch):  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    customer = await factories.customer(session, shop)
    other = await factories.customer(session, shop)
    monkeypatch.setattr(layout, "get_settings", lambda: SimpleNamespace(public_url="https://shop.example/"))

    def add(owner, provider="card", status=PaymentStatus.PENDING, expires=None):  # type: ignore[no-untyped-def]
        payment = Payment(
            shop_id=shop.id,
            customer_id=owner.id,
            amount=50000,
            provider=provider,
            purpose=PaymentPurpose.TOPUP,
            idempotency_key=str(uuid4()),
            status=status,
            expires_at=expires,
        )
        session.add(payment)
        return payment

    crypto = add(customer, "ton")
    cards = [add(customer) for _ in range(9)]
    add(other)
    add(customer, status=PaymentStatus.PAID)
    add(customer, expires=utcnow() - timedelta(hours=1))
    await session.flush()
    t = Texts("fa")
    cfg = {"account_keyboard_layout": [["tickets", "pending_payments"], ["crypto_review"]]}
    kb = await layout.account_keyboard(session, customer, t, cfg)
    assert [b.callback_data for row in kb.inline_keyboard for b in row] == [
        Ticket(action="list").pack(),
        Wallet(action="pending_payments").pack(),
        Nav(to="home").pack(),
    ]
    assert await layout.payment_keyboard(session, customer, t, cfg, "crypto_review", 0) is None
    cfg["crypto_enabled"] = True
    kb = await layout.account_keyboard(session, customer, t, cfg)
    assert kb.inline_keyboard[1][0].callback_data == Wallet(action="crypto_review").pack()
    for action, before, expected in [
        ("crypto_review", 0, [crypto]),
        ("pending_payments", 0, cards[:0:-1]),
        ("pending_payments", cards[1].id, cards[:1]),
    ]:
        links = await layout.payment_keyboard(session, customer, t, cfg, action, before)
        assert [b.web_app.url for row in links.inline_keyboard for b in row if b.web_app] == [
            f"https://shop.example/app/payment/{p.id}" for p in expected
        ]
    cfg["miniapp_enabled"] = False
    assert await layout.payment_keyboard(session, customer, t, cfg, "pending_payments", 0) is None
