"""Database models for the Foxima Full-Parity Extension Pack."""

from __future__ import annotations

from datetime import datetime
from typing import Any

from sqlalchemy import (
    JSON,
    BigInteger,
    Boolean,
    ForeignKey,
    Index,
    Integer,
    String,
    Text,
    UniqueConstraint,
)
from sqlalchemy.orm import Mapped, mapped_column

from paurubot.db.base import Base, TimestampMixin, UpdatedMixin


class ConfigFileRule(UpdatedMixin, Base):
    """Per-panel / per-config filename, extension and caption rules for auto file delivery."""

    __tablename__ = "config_file_rules"
    __table_args__ = (Index("ix_config_file_rules_shop_panel", "shop_id", "panel_id"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"))
    panel_id: Mapped[int | None] = mapped_column(ForeignKey("panels.id", ondelete="CASCADE"), nullable=True)
    target_key: Mapped[str] = mapped_column(String(160), default="*")
    filename_template: Mapped[str] = mapped_column(String(160), default="{username}")
    extension: Mapped[str] = mapped_column(String(16), default="txt")
    caption_template: Mapped[str] = mapped_column(Text, default="")
    is_active: Mapped[bool] = mapped_column(Boolean, default=True)


class NationalShelf(UpdatedMixin, Base):
    """Dedicated backup-inventory shelf for national-network (emergency) sales."""

    __tablename__ = "national_shelves"
    __table_args__ = (UniqueConstraint("shop_id", "name", name="uq_national_shelves_shop_name"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"))
    name: Mapped[str] = mapped_column(String(120))
    source_panel_id: Mapped[int | None] = mapped_column(
        ForeignKey("panels.id", ondelete="SET NULL"), nullable=True
    )
    description: Mapped[str] = mapped_column(String(300), default="")
    is_active: Mapped[bool] = mapped_column(Boolean, default=True)


class NationalShelfMap(TimestampMixin, Base):
    """Maps a source panel/category to an emergency national shelf."""

    __tablename__ = "national_shelf_maps"
    __table_args__ = (
        Index("ix_national_shelf_maps_shop_source", "shop_id", "source_panel_id", "category_id"),
    )

    id: Mapped[int] = mapped_column(primary_key=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"))
    shelf_id: Mapped[int] = mapped_column(ForeignKey("national_shelves.id", ondelete="CASCADE"))
    source_panel_id: Mapped[int | None] = mapped_column(
        ForeignKey("panels.id", ondelete="SET NULL"), nullable=True
    )
    category_id: Mapped[int | None] = mapped_column(
        ForeignKey("categories.id", ondelete="SET NULL"), nullable=True
    )
    category_name: Mapped[str] = mapped_column(String(120), default="")


class NationalShelfItem(UpdatedMixin, Base):
    """Individual pre-stocked config inside a national-network shelf."""

    __tablename__ = "national_shelf_items"
    __table_args__ = (Index("ix_national_shelf_items_shelf_status", "shelf_id", "status"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"))
    shelf_id: Mapped[int] = mapped_column(ForeignKey("national_shelves.id", ondelete="CASCADE"))
    payload: Mapped[str] = mapped_column(Text)
    label: Mapped[str] = mapped_column(String(160), default="")
    status: Mapped[str] = mapped_column(String(24), default="available")
    assigned_customer_id: Mapped[int | None] = mapped_column(
        ForeignKey("customers.id", ondelete="SET NULL"), nullable=True
    )
    delivered_at: Mapped[datetime | None] = mapped_column(nullable=True)


class ServiceCustomerNote(UpdatedMixin, Base):
    """Customer-editable personal note on their own service (separate from staff_note)."""

    __tablename__ = "service_customer_notes"
    __table_args__ = (UniqueConstraint("service_id", name="uq_service_customer_notes_service"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"))
    service_id: Mapped[int] = mapped_column(ForeignKey("services.id", ondelete="CASCADE"))
    customer_id: Mapped[int] = mapped_column(ForeignKey("customers.id", ondelete="CASCADE"))
    note: Mapped[str] = mapped_column(String(500), default="")
    previous_note: Mapped[str] = mapped_column(String(500), default="")


class ServiceDispute(UpdatedMixin, Base):
    """Customer-filed problem/outage report attached directly to a service."""

    __tablename__ = "service_disputes"
    __table_args__ = (Index("ix_service_disputes_shop_status", "shop_id", "status"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"))
    service_id: Mapped[int] = mapped_column(ForeignKey("services.id", ondelete="CASCADE"))
    customer_id: Mapped[int] = mapped_column(ForeignKey("customers.id", ondelete="CASCADE"))
    category: Mapped[str] = mapped_column(String(48), default="connection")
    message: Mapped[str] = mapped_column(Text)
    province: Mapped[str | None] = mapped_column(String(48), nullable=True)
    operators: Mapped[list[str] | None] = mapped_column(JSON, nullable=True)
    status: Mapped[str] = mapped_column(String(24), default="open")
    staff_reply: Mapped[str] = mapped_column(Text, default="")
    resolved_by_staff_id: Mapped[int | None] = mapped_column(
        ForeignKey("staff.id", ondelete="SET NULL"), nullable=True
    )
    resolved_at: Mapped[datetime | None] = mapped_column(nullable=True)


class TestAccountUserOverride(UpdatedMixin, Base):
    """Per-user trial quota override (extra allowance or explicit block)."""

    __tablename__ = "test_account_user_overrides"
    __table_args__ = (UniqueConstraint("shop_id", "customer_id", "panel_id", name="uq_test_override_scope"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"))
    customer_id: Mapped[int] = mapped_column(ForeignKey("customers.id", ondelete="CASCADE"))
    panel_id: Mapped[int | None] = mapped_column(ForeignKey("panels.id", ondelete="CASCADE"), nullable=True)
    max_trials: Mapped[int] = mapped_column(Integer, default=1)
    blocked: Mapped[bool] = mapped_column(Boolean, default=False)
    note: Mapped[str] = mapped_column(String(240), default="")


class SectionMedia(UpdatedMixin, Base):
    """Per-section photo/GIF/sticker banner across all 10 bot sections."""

    __tablename__ = "section_media"
    __table_args__ = (UniqueConstraint("shop_id", "section_id", name="uq_section_media_shop_section"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"))
    section_id: Mapped[str] = mapped_column(String(32))
    media_type: Mapped[str] = mapped_column(String(24), default="photo")
    file_id: Mapped[str] = mapped_column(String(255), default="")
    caption: Mapped[str] = mapped_column(Text, default="")
    is_active: Mapped[bool] = mapped_column(Boolean, default=True)


class CardAccessRule(UpdatedMixin, Base):
    """Per-card whitelist, per-user card block, and auto-approval exceptions."""

    __tablename__ = "card_access_rules"
    __table_args__ = (Index("ix_card_access_rules_shop_kind", "shop_id", "rule_kind"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"))
    card_number: Mapped[str] = mapped_column(String(32))
    customer_id: Mapped[int] = mapped_column(ForeignKey("customers.id", ondelete="CASCADE"))
    rule_kind: Mapped[str] = mapped_column(String(24))
    note: Mapped[str] = mapped_column(String(240), default="")


class CryptoHashClaim(UpdatedMixin, Base):
    """Submitted/verified crypto tx hashes (manual or auto-checked) with replay protection."""

    __tablename__ = "crypto_hash_claims"
    __table_args__ = (
        UniqueConstraint("chain", "tx_hash", name="uq_crypto_hash_claims_chain_hash"),
        Index("ix_crypto_hash_claims_shop_status", "shop_id", "status"),
    )

    id: Mapped[int] = mapped_column(primary_key=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"))
    payment_id: Mapped[int | None] = mapped_column(
        ForeignKey("payments.id", ondelete="SET NULL"), nullable=True
    )
    customer_id: Mapped[int] = mapped_column(ForeignKey("customers.id", ondelete="CASCADE"))
    network: Mapped[str] = mapped_column(String(24))
    chain: Mapped[str] = mapped_column(String(16))
    tx_hash: Mapped[str] = mapped_column(String(128))
    sender_address: Mapped[str] = mapped_column(String(128), default="")
    receipt_file_id: Mapped[str] = mapped_column(String(255), default="")
    expected_units: Mapped[int] = mapped_column(default=0)
    received_units: Mapped[int] = mapped_column(default=0)
    status: Mapped[str] = mapped_column(String(24), default="pending")
    detail: Mapped[str] = mapped_column(String(240), default="")


class TronadoDisputeEvent(TimestampMixin, Base):
    """Dispute lifecycle events delivered by Tronado webhooks."""

    __tablename__ = "tronado_dispute_events"
    __table_args__ = (
        UniqueConstraint("event_id", name="uq_tronado_dispute_event_id"),
        Index("ix_tronado_dispute_shop_dispute", "shop_id", "dispute_id"),
    )

    id: Mapped[int] = mapped_column(primary_key=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"))
    payment_id: Mapped[int | None] = mapped_column(
        ForeignKey("payments.id", ondelete="SET NULL"), nullable=True
    )
    dispute_id: Mapped[str] = mapped_column(String(96))
    event_id: Mapped[str] = mapped_column(String(128))
    status: Mapped[str] = mapped_column(String(32), default="open")
    payload: Mapped[dict[str, Any]] = mapped_column(JSON, default=dict)


class TemporaryBotText(UpdatedMixin, Base):
    """Temporary override for a bot text key (1 minute to 72 hours) with auto-revert."""

    __tablename__ = "temporary_bot_texts"
    __table_args__ = (UniqueConstraint("shop_id", "lang", "text_key", name="uq_temp_bot_texts_key"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"))
    lang: Mapped[str] = mapped_column(String(8), default="fa")
    text_key: Mapped[str] = mapped_column(String(96))
    original_value: Mapped[str] = mapped_column(Text, default="")
    temporary_value: Mapped[str] = mapped_column(Text)
    expires_at: Mapped[datetime] = mapped_column(index=True)
    created_by_staff_id: Mapped[int | None] = mapped_column(
        ForeignKey("staff.id", ondelete="SET NULL"), nullable=True
    )


class UiDecorMessage(TimestampMixin, Base):
    """Ephemeral decorative messages sent in private chats so they can be auto-deleted."""

    __tablename__ = "ui_decor_messages"
    __table_args__ = (Index("ix_ui_decor_shop_tg", "shop_id", "telegram_id"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"))
    telegram_id: Mapped[int] = mapped_column()
    message_id: Mapped[int] = mapped_column()
    kind: Mapped[str] = mapped_column(String(32), default="banner")


class ClientTelemetryEvent(TimestampMixin, Base):
    """Mini App client-side error logs and UI action telemetry."""

    __tablename__ = "client_telemetry_events"
    __table_args__ = (Index("ix_client_telemetry_shop_kind", "shop_id", "kind"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"))
    customer_id: Mapped[int | None] = mapped_column(
        ForeignKey("customers.id", ondelete="SET NULL"), nullable=True
    )
    kind: Mapped[str] = mapped_column(String(24), default="ui_action")
    action: Mapped[str] = mapped_column(String(96), default="")
    screen: Mapped[str] = mapped_column(String(64), default="")
    detail: Mapped[dict[str, Any]] = mapped_column(JSON, default=dict)


class PublicTrustQueue(TimestampMixin, Base):
    """Queued trust-channel announcements filtered by per-event toggles."""

    __tablename__ = "public_trust_queue"
    __table_args__ = (Index("ix_public_trust_queue_status", "shop_id", "status"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"))
    event_kind: Mapped[str] = mapped_column(String(32))
    text: Mapped[str] = mapped_column(Text)
    cta_label: Mapped[str] = mapped_column(String(64), default="")
    cta_url: Mapped[str] = mapped_column(String(255), default="")
    status: Mapped[str] = mapped_column(String(16), default="pending")
    sent_at: Mapped[datetime | None] = mapped_column(nullable=True)


class CardSmsDeposit(UpdatedMixin, Base):
    """A bank SMS deposit that matched no open card payment (Forapp-style review queue)."""

    __tablename__ = "card_sms_deposits"
    __table_args__ = (
        UniqueConstraint("shop_id", "fingerprint", name="uq_card_sms_deposit_fingerprint"),
        Index("ix_card_sms_deposits_shop_status", "shop_id", "status"),
    )

    id: Mapped[int] = mapped_column(primary_key=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"))
    fingerprint: Mapped[str] = mapped_column(String(64))
    amount_rial: Mapped[int] = mapped_column(BigInteger, default=0)
    text: Mapped[str] = mapped_column(Text, default="")
    status: Mapped[str] = mapped_column(String(16), default="pending")
    payment_id: Mapped[int | None] = mapped_column(
        ForeignKey("payments.id", ondelete="SET NULL"), nullable=True
    )
    note: Mapped[str] = mapped_column(String(240), default="")
