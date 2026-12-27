"""Partner (commission / parent-gateway) mode models for dedicated Own Bots (v0.1.3)."""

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

from paurubot.db.base import Base, TimestampMixin, UpdatedMixin, UTCDateTime, utcnow


class PartnerPreset(Base, UpdatedMixin):
    """Reusable partner package (e.g. Bronze / Silver / VIP) applied in one click."""

    __tablename__ = "partner_presets"
    __table_args__ = (UniqueConstraint("parent_shop_id", "name", name="uq_partner_preset_name"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    parent_shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"), index=True)
    name: Mapped[str] = mapped_column(String(64))
    description: Mapped[str] = mapped_column(Text, default="")
    # Commission & settlement policy
    commission_mode: Mapped[str] = mapped_column(String(16), default="percent")
    commission_percent: Mapped[int] = mapped_column(Integer, default=20)
    renewal_commission_percent: Mapped[int | None] = mapped_column(Integer)
    # [{"min_sales": 0, "percent": 20}, {"min_sales": 20000000, "percent": 25}]
    commission_tiers: Mapped[list[dict[str, Any]]] = mapped_column(JSON, default=list)
    settlement_hold_days: Mapped[int] = mapped_column(Integer, default=3)
    min_payout_amount: Mapped[int] = mapped_column(BigInteger, default=100_000)
    # Floor pricing
    min_price_per_gb: Mapped[int] = mapped_column(BigInteger, default=0)
    min_price_per_day: Mapped[int] = mapped_column(BigInteger, default=0)
    allow_unlimited_gb: Mapped[bool] = mapped_column(Boolean, default=False)
    min_unlimited_gb_price: Mapped[int] = mapped_column(BigInteger, default=0)
    allow_unlimited_days: Mapped[bool] = mapped_column(Boolean, default=False)
    min_unlimited_days_price: Mapped[int] = mapped_column(BigInteger, default=0)
    # Gateways & anti-abuse
    allowed_gateways: Mapped[list[str]] = mapped_column(JSON, default=list)
    allow_trials: Mapped[bool] = mapped_column(Boolean, default=False)
    trial_max_gb: Mapped[int] = mapped_column(Integer, default=1)
    trial_max_days: Mapped[int] = mapped_column(Integer, default=1)
    trial_max_daily: Mapped[int] = mapped_column(Integer, default=10)
    trial_ratio_min_trials: Mapped[int] = mapped_column(Integer, default=20)
    trial_ratio_max_per_sale: Mapped[int] = mapped_column(Integer, default=15)
    allow_discounts: Mapped[bool] = mapped_column(Boolean, default=False)
    max_active_services: Mapped[int] = mapped_column(Integer, default=0)
    daily_gb_cap: Mapped[int] = mapped_column(Integer, default=0)
    watermark_text: Mapped[str] = mapped_column(String(200), default="")
    # Panels specs (list of {parent_panel_id, role_id, allowed_group_ids, overrides, data_limit_bytes, max_users})
    panels: Mapped[list[dict[str, Any]]] = mapped_column(JSON, default=list)
    # Optional feature overrides applied on top of global child defaults
    feature_overrides: Mapped[dict[str, Any]] = mapped_column(JSON, default=dict)
    # Auto-clone starter plans on onboarding
    clone_starter_plans: Mapped[bool] = mapped_column(Boolean, default=True)
    starter_plan_markup_pct: Mapped[int] = mapped_column(Integer, default=20)


class PartnerBotConfig(Base, UpdatedMixin):
    """Configuration for a partner own-bot selling on parent panels with parent gateways."""

    __tablename__ = "partner_bot_configs"

    id: Mapped[int] = mapped_column(primary_key=True)
    parent_shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"), index=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"), unique=True, index=True)
    customer_id: Mapped[int] = mapped_column(ForeignKey("customers.id", ondelete="CASCADE"), index=True)
    preset_id: Mapped[int | None] = mapped_column(
        ForeignKey("partner_presets.id", ondelete="SET NULL"), index=True
    )
    # Commission mode selectable per partner: "percent" (% of sale) or "markup" (sale - floor)
    commission_mode: Mapped[str] = mapped_column(String(16), default="percent")
    commission_percent: Mapped[int] = mapped_column(Integer, default=20)
    # Separate percentage for renewals (NULL = same as purchase / tier)
    renewal_commission_percent: Mapped[int | None] = mapped_column(Integer)
    # Tiered monthly sales commission: [{"min_sales": 20000000, "percent": 25}, ...]
    commission_tiers: Mapped[list[dict[str, Any]]] = mapped_column(JSON, default=list)
    # Maturation / hold days before earned share becomes payable (0 = instant)
    settlement_hold_days: Mapped[int] = mapped_column(Integer, default=3)
    min_payout_amount: Mapped[int] = mapped_column(BigInteger, default=100_000)
    # Partner's registered payout account: {"method": "card"|"sheba"|"usdt", "value": "...", "holder": "..."}
    payout_destination: Mapped[dict[str, Any]] = mapped_column(JSON, default=dict)
    # Floor pricing rules (Toman)
    min_price_per_gb: Mapped[int] = mapped_column(BigInteger, default=0)
    min_price_per_day: Mapped[int] = mapped_column(BigInteger, default=0)
    allow_unlimited_gb: Mapped[bool] = mapped_column(Boolean, default=False)
    min_unlimited_gb_price: Mapped[int] = mapped_column(BigInteger, default=0)
    allow_unlimited_days: Mapped[bool] = mapped_column(Boolean, default=False)
    min_unlimited_days_price: Mapped[int] = mapped_column(BigInteger, default=0)
    # Parent payment gateways enabled for this partner bot (e.g. ["tonpay", "zarinpal"])
    allowed_gateways: Mapped[list[str]] = mapped_column(JSON, default=list)
    # Per-gateway credential overrides for this partner, e.g. {"tonpay": {"tonpay_api_key": "..."}}
    gateway_overrides: Mapped[dict[str, Any]] = mapped_column(JSON, default=dict)
    # Anti-bypass & trial-to-paid abuse guards
    allow_trials: Mapped[bool] = mapped_column(Boolean, default=False)
    trial_max_gb: Mapped[int] = mapped_column(Integer, default=1)
    trial_max_days: Mapped[int] = mapped_column(Integer, default=1)
    trial_max_daily: Mapped[int] = mapped_column(Integer, default=10)
    trial_ratio_min_trials: Mapped[int] = mapped_column(Integer, default=20)
    trial_ratio_max_per_sale: Mapped[int] = mapped_column(Integer, default=15)
    trial_auto_paused: Mapped[bool] = mapped_column(Boolean, default=False)
    allow_discounts: Mapped[bool] = mapped_column(Boolean, default=False)
    # Safety caps (0 = unlimited)
    max_active_services: Mapped[int] = mapped_column(Integer, default=0)
    daily_gb_cap: Mapped[int] = mapped_column(Integer, default=0)
    # Branding watermark appended to child messages unless `remove_watermark` feature is unlocked
    watermark_text: Mapped[str] = mapped_column(String(200), default="")
    # Panel quota warning threshold (e.g. 80%)
    panel_quota_warn_pct: Mapped[int] = mapped_column(Integer, default=80)
    panel_quota_warned_at: Mapped[datetime | None] = mapped_column(UTCDateTime())
    # Instant kill-switch for new sales (existing customer services stay online)
    hold_sales: Mapped[bool] = mapped_column(Boolean, default=False)


class PartnerPanelBinding(Base, UpdatedMixin):
    """One parent panel bound to a partner bot (auto-created hidden admin or shared fallback)."""

    __tablename__ = "partner_panel_bindings"
    __table_args__ = (UniqueConstraint("shop_id", "parent_panel_id", name="uq_partner_panel_binding"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"), index=True)
    parent_panel_id: Mapped[int] = mapped_column(ForeignKey("panels.id", ondelete="RESTRICT"), index=True)
    # Isolated child Panel row logging in with the auto-created hidden admin credentials.
    child_panel_id: Mapped[int | None] = mapped_column(
        ForeignKey("panels.id", ondelete="SET NULL"), index=True
    )
    provision_mode: Mapped[str] = mapped_column(String(24), default="auto_admin")
    # Stored for parent ops only; NEVER exposed to partner APIs.
    panel_admin_username: Mapped[str | None] = mapped_column(String(96))
    role_id: Mapped[int | None] = mapped_column(Integer)
    # Exact PasarGuard groups / Marzban inbounds / Marzneshin services allowed by parent.
    allowed_group_ids: Mapped[list[str]] = mapped_column(JSON, default=list)
    # Optional per-panel floor overrides (NULL = inherit from PartnerBotConfig)
    min_price_per_gb_override: Mapped[int | None] = mapped_column(BigInteger)
    min_price_per_day_override: Mapped[int | None] = mapped_column(BigInteger)
    # Safety limits passed to create_admin on the panel (0 / NULL = unlimited)
    data_limit_bytes: Mapped[int] = mapped_column(BigInteger, default=0)
    max_users: Mapped[int | None] = mapped_column(Integer)
    is_active: Mapped[bool] = mapped_column(Boolean, default=True)


class PartnerOrderLedger(Base, TimestampMixin):
    """Immutable financial snapshot recorded when a partner-bot order completes."""

    __tablename__ = "partner_order_ledger"
    __table_args__ = (Index("ix_partner_ledger_shop_status", "shop_id", "status"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    parent_shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"), index=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"), index=True)
    order_id: Mapped[int] = mapped_column(
        ForeignKey("orders.id", ondelete="CASCADE"), unique=True, index=True
    )
    panel_id: Mapped[int | None] = mapped_column(ForeignKey("panels.id", ondelete="SET NULL"))
    order_kind: Mapped[str] = mapped_column(String(24), default="purchase")
    sale_amount: Mapped[int] = mapped_column(BigInteger, default=0)
    floor_cost: Mapped[int] = mapped_column(BigInteger, default=0)
    data_gb: Mapped[int] = mapped_column(Integer, default=0)
    days: Mapped[int] = mapped_column(Integer, default=0)
    commission_mode: Mapped[str] = mapped_column(String(16), default="percent")
    commission_percent: Mapped[int] = mapped_column(Integer, default=0)
    partner_share: Mapped[int] = mapped_column(BigInteger, default=0)
    # When this share matures past settlement_hold_days and becomes withdrawable
    matures_at: Mapped[datetime] = mapped_column(UTCDateTime(), default=utcnow)
    status: Mapped[str] = mapped_column(String(16), default="earned")  # earned | reversed
    reversed_at: Mapped[datetime | None] = mapped_column(UTCDateTime())


class PartnerPayout(Base):
    """Manual or wallet-credited settlement payout recorded by parent staff for a partner bot."""

    __tablename__ = "partner_payouts"
    __table_args__ = (Index("ix_partner_payouts_shop_paid", "shop_id", "paid_at"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    parent_shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"), index=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"), index=True)
    amount: Mapped[int] = mapped_column(BigInteger)
    method: Mapped[str] = mapped_column(
        String(24), default="manual"
    )  # manual | card | sheba | usdt | parent_wallet
    reference: Mapped[str] = mapped_column(String(128), default="")
    note: Mapped[str] = mapped_column(Text, default="")
    staff_id: Mapped[int | None] = mapped_column(ForeignKey("staff.id", ondelete="SET NULL"))
    paid_at: Mapped[datetime] = mapped_column(UTCDateTime(), default=utcnow)


class PartnerPayoutRequest(Base, TimestampMixin):
    """Settlement withdrawal request submitted by a partner from their bot/panel."""

    __tablename__ = "partner_payout_requests"
    __table_args__ = (Index("ix_partner_payout_req_parent_status", "parent_shop_id", "status"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    parent_shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"), index=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"), index=True)
    customer_id: Mapped[int] = mapped_column(ForeignKey("customers.id", ondelete="CASCADE"), index=True)
    amount: Mapped[int] = mapped_column(BigInteger)
    method: Mapped[str] = mapped_column(String(24), default="card")  # card | sheba | usdt | parent_wallet
    destination: Mapped[str] = mapped_column(String(160), default="")
    holder_name: Mapped[str] = mapped_column(String(96), default="")
    status: Mapped[str] = mapped_column(String(16), default="pending")  # pending | paid | rejected
    reference: Mapped[str] = mapped_column(String(128), default="")
    admin_note: Mapped[str] = mapped_column(Text, default="")
    payout_id: Mapped[int | None] = mapped_column(ForeignKey("partner_payouts.id", ondelete="SET NULL"))
    reviewed_by_staff_id: Mapped[int | None] = mapped_column(ForeignKey("staff.id", ondelete="SET NULL"))
    reviewed_at: Mapped[datetime | None] = mapped_column(UTCDateTime())


class PartnerApplication(Base, UpdatedMixin):
    """Two-step partner onboarding: customer applies WITHOUT token; token is unlocked ONLY after approval."""

    __tablename__ = "partner_applications"
    __table_args__ = (Index("ix_partner_app_parent_status", "parent_shop_id", "status"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    parent_shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"), index=True)
    customer_id: Mapped[int] = mapped_column(ForeignKey("customers.id", ondelete="CASCADE"), index=True)
    # pending -> approved (token submission unlocked) -> completed | rejected
    status: Mapped[str] = mapped_column(String(20), default="pending")
    contact_info: Mapped[str] = mapped_column(String(160), default="")
    channel_or_brand: Mapped[str] = mapped_column(String(160), default="")
    expected_monthly_sales: Mapped[str] = mapped_column(String(96), default="")
    note: Mapped[str] = mapped_column(Text, default="")
    # Chosen by parent upon approval
    preset_id: Mapped[int | None] = mapped_column(ForeignKey("partner_presets.id", ondelete="SET NULL"))
    approved_config: Mapped[dict[str, Any]] = mapped_column(JSON, default=dict)
    created_shop_id: Mapped[int | None] = mapped_column(ForeignKey("shops.id", ondelete="SET NULL"))
    reviewed_by_staff_id: Mapped[int | None] = mapped_column(ForeignKey("staff.id", ondelete="SET NULL"))
    admin_note: Mapped[str] = mapped_column(Text, default="")
    reviewed_at: Mapped[datetime | None] = mapped_column(UTCDateTime())
    completed_at: Mapped[datetime | None] = mapped_column(UTCDateTime())


class PartnerTicket(Base, UpdatedMixin):
    """Direct high-priority support ticket from a child-bot owner to the main-shop admin."""

    __tablename__ = "partner_tickets"
    __table_args__ = (Index("ix_partner_tickets_parent_status", "parent_shop_id", "status"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    parent_shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"), index=True)
    shop_id: Mapped[int] = mapped_column(ForeignKey("shops.id", ondelete="CASCADE"), index=True)
    customer_id: Mapped[int] = mapped_column(ForeignKey("customers.id", ondelete="CASCADE"), index=True)
    subject: Mapped[str] = mapped_column(String(140))
    priority: Mapped[str] = mapped_column(String(16), default="high")  # normal | high | urgent
    status: Mapped[str] = mapped_column(String(16), default="open")  # open | answered | closed
    related_order_id: Mapped[int | None] = mapped_column(Integer)
    related_service_id: Mapped[int | None] = mapped_column(Integer)
    closed_at: Mapped[datetime | None] = mapped_column(UTCDateTime())


class PartnerTicketMessage(Base, TimestampMixin):
    """Message inside a PartnerTicket thread."""

    __tablename__ = "partner_ticket_messages"

    id: Mapped[int] = mapped_column(primary_key=True)
    ticket_id: Mapped[int] = mapped_column(ForeignKey("partner_tickets.id", ondelete="CASCADE"), index=True)
    author_type: Mapped[str] = mapped_column(String(16))  # partner | staff
    author_id: Mapped[int | None] = mapped_column(Integer)
    body: Mapped[str] = mapped_column(Text)
