"""The Foxima admin tables that now have a consumer: file names, section banners, timed texts
and the per-customer trial block."""

from __future__ import annotations

from datetime import timedelta

from paurubot.core import settings as shop_settings
from paurubot.core import trials
from paurubot.core.card_rules import deny_reason
from paurubot.db.base import utcnow
from paurubot.db.models.foxima import (
    CardAccessRule,
    ConfigFileRule,
    TemporaryBotText,
)
from paurubot.db.models.foxima import (
    TestAccountUserOverride as TrialBlock,
)
from paurubot.foxima import services_ext as fx_svc
from paurubot.i18n import texts_for
from tests import factories


async def test_delivery_file_uses_the_shop_rule(session) -> None:  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    session.add(
        ConfigFileRule(
            shop_id=shop.id,
            panel_id=None,
            target_key="all_configs",
            filename_template="cfg-{username}",
            extension="conf",
            caption_template="file {username}",
            is_active=True,
        )
    )
    await session.flush()

    rendered = await fx_svc.render_delivery_file(
        session,
        shop_id=shop.id,
        target_key="all_configs",
        username="ab",
        payload_text="vless://x",
    )
    assert rendered.filename == "cfg-ab.conf"
    assert rendered.caption == "file ab"
    assert rendered.content == b"vless://x"

    # A different target keeps the defaults instead of borrowing that rule.
    plain = await fx_svc.render_delivery_file(
        session,
        shop_id=shop.id,
        target_key="wireguard",
        username="ab",
        payload_text="[Interface]",
        default_extension="conf",
    )
    assert plain.filename == "ab.conf"


async def test_temporary_text_wins_until_it_expires(session) -> None:  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    session.add(
        TemporaryBotText(
            shop_id=shop.id,
            lang="fa",
            text_key="welcome",
            temporary_value="special",
            expires_at=utcnow() + timedelta(hours=1),
        )
    )
    session.add(
        TemporaryBotText(
            shop_id=shop.id,
            lang="fa",
            text_key="help",
            temporary_value="expired",
            expires_at=utcnow() - timedelta(hours=1),
        )
    )
    await session.flush()

    texts = await texts_for(session, shop.id, "fa")
    assert texts("welcome") == "special"
    assert texts("help") != "expired"


async def test_shop_wide_trial_block_stops_eligibility(session) -> None:  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    customer = await factories.customer(session, shop)
    await shop_settings.set_many(session, shop.id, {"trial_enabled": True})
    session.add(
        TrialBlock(
            shop_id=shop.id,
            customer_id=customer.id,
            panel_id=None,
            max_trials=0,
            blocked=True,
        )
    )
    await session.flush()

    assert await trials.eligibility(session, customer) == "trial_user_blocked"


async def test_card_rules_block_one_customer_and_whitelist_others(session) -> None:  # type: ignore[no-untyped-def]
    shop = await factories.shop(session)
    blocked = await factories.customer(session, shop)
    allowed = await factories.customer(session, shop)
    session.add(
        CardAccessRule(
            shop_id=shop.id,
            card_number="",
            customer_id=blocked.id,
            rule_kind="block",
        )
    )
    await session.flush()
    assert await deny_reason(session, shop.id, blocked.id) == "card_blocked"
    assert await deny_reason(session, shop.id, allowed.id) is None

    session.add(
        CardAccessRule(
            shop_id=shop.id,
            card_number="",
            customer_id=allowed.id,
            rule_kind="whitelist",
        )
    )
    await session.flush()
    assert await deny_reason(session, shop.id, allowed.id) is None
    assert await deny_reason(session, shop.id, blocked.id) == "card_blocked"

    other = await factories.customer(session, shop)
    assert await deny_reason(session, shop.id, other.id) == "card_not_allowed"


def test_rich_service_card_is_a_table_only_when_asked() -> None:
    from types import SimpleNamespace

    from paurubot.bot.views import service_card
    from paurubot.db.models.enums import ServiceStatus
    from paurubot.i18n import Texts
    from paurubot.panels import GB

    texts = Texts("en")
    service = SimpleNamespace(
        data_limit=50 * GB,
        used_bytes=10 * GB,
        expire_at=None,
        panel=None,
        panel_username="user_1",
        label=None,
        panel_data={"password": "pw"},
        status=ServiceStatus.ACTIVE,
        subscription_url="https://sub.example/x",
    )
    rich = service_card(texts, service, "https://sub.example/x", rich=True)
    assert "<blockquote>" in rich and "Username" in rich and "user_1" in rich
    plain = service_card(texts, service, "https://sub.example/x")
    assert "<blockquote>" not in plain
