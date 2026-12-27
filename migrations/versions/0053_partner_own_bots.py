"""Partner own-bots, presets, payout requests, approval-first onboarding, and partner desk.

Revision ID: 0053_partner_own_bots
Revises: 0052_foxima_full_parity
Create Date: 2026-11-28
"""

from __future__ import annotations

import sqlalchemy as sa
from alembic import op

revision = "0053_partner_own_bots"
down_revision = "0052_foxima_full_parity"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.add_column("shops", sa.Column("own_mode", sa.String(length=24), nullable=True))
    op.add_column("shops", sa.Column("own_owner_customer_id", sa.BigInteger(), nullable=True))
    op.create_foreign_key(
        "fk_shops_own_owner_customer_id",
        "shops",
        "customers",
        ["own_owner_customer_id"],
        ["id"],
        ondelete="SET NULL",
    )

    op.create_table(
        "partner_presets",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column(
            "parent_shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column("name", sa.String(length=64), nullable=False),
        sa.Column("description", sa.Text(), nullable=False, server_default=""),
        sa.Column("commission_mode", sa.String(length=16), nullable=False, server_default="percent"),
        sa.Column("commission_percent", sa.Integer(), nullable=False, server_default="20"),
        sa.Column("renewal_commission_percent", sa.Integer(), nullable=True),
        sa.Column("commission_tiers", sa.JSON(), nullable=False),
        sa.Column("settlement_hold_days", sa.Integer(), nullable=False, server_default="3"),
        sa.Column("min_payout_amount", sa.BigInteger(), nullable=False, server_default="100000"),
        sa.Column("min_price_per_gb", sa.BigInteger(), nullable=False, server_default="0"),
        sa.Column("min_price_per_day", sa.BigInteger(), nullable=False, server_default="0"),
        sa.Column("allow_unlimited_gb", sa.Boolean(), nullable=False, server_default=sa.false()),
        sa.Column("min_unlimited_gb_price", sa.BigInteger(), nullable=False, server_default="0"),
        sa.Column("allow_unlimited_days", sa.Boolean(), nullable=False, server_default=sa.false()),
        sa.Column("min_unlimited_days_price", sa.BigInteger(), nullable=False, server_default="0"),
        sa.Column("allowed_gateways", sa.JSON(), nullable=False),
        sa.Column("allow_trials", sa.Boolean(), nullable=False, server_default=sa.false()),
        sa.Column("trial_max_gb", sa.Integer(), nullable=False, server_default="1"),
        sa.Column("trial_max_days", sa.Integer(), nullable=False, server_default="1"),
        sa.Column("trial_max_daily", sa.Integer(), nullable=False, server_default="10"),
        sa.Column("trial_ratio_min_trials", sa.Integer(), nullable=False, server_default="20"),
        sa.Column("trial_ratio_max_per_sale", sa.Integer(), nullable=False, server_default="15"),
        sa.Column("allow_discounts", sa.Boolean(), nullable=False, server_default=sa.false()),
        sa.Column("max_active_services", sa.Integer(), nullable=False, server_default="0"),
        sa.Column("daily_gb_cap", sa.Integer(), nullable=False, server_default="0"),
        sa.Column("watermark_text", sa.String(length=200), nullable=False, server_default=""),
        sa.Column("panels", sa.JSON(), nullable=False),
        sa.Column("feature_overrides", sa.JSON(), nullable=False),
        sa.Column("clone_starter_plans", sa.Boolean(), nullable=False, server_default=sa.true()),
        sa.Column("starter_plan_markup_pct", sa.Integer(), nullable=False, server_default="20"),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False, server_default=sa.func.now()),
        sa.Column("updated_at", sa.DateTime(timezone=True), nullable=False, server_default=sa.func.now()),
        sa.UniqueConstraint("parent_shop_id", "name", name="uq_partner_preset_name"),
    )
    op.create_index("ix_partner_presets_parent_shop_id", "partner_presets", ["parent_shop_id"])

    op.create_table(
        "partner_bot_configs",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column(
            "parent_shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column(
            "customer_id", sa.BigInteger(), sa.ForeignKey("customers.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column(
            "preset_id",
            sa.BigInteger(),
            sa.ForeignKey("partner_presets.id", ondelete="SET NULL"),
            nullable=True,
        ),
        sa.Column("commission_mode", sa.String(length=16), nullable=False, server_default="percent"),
        sa.Column("commission_percent", sa.Integer(), nullable=False, server_default="20"),
        sa.Column("renewal_commission_percent", sa.Integer(), nullable=True),
        sa.Column("commission_tiers", sa.JSON(), nullable=False),
        sa.Column("settlement_hold_days", sa.Integer(), nullable=False, server_default="3"),
        sa.Column("min_payout_amount", sa.BigInteger(), nullable=False, server_default="100000"),
        sa.Column("payout_destination", sa.JSON(), nullable=False),
        sa.Column("min_price_per_gb", sa.BigInteger(), nullable=False, server_default="0"),
        sa.Column("min_price_per_day", sa.BigInteger(), nullable=False, server_default="0"),
        sa.Column("allow_unlimited_gb", sa.Boolean(), nullable=False, server_default=sa.false()),
        sa.Column("min_unlimited_gb_price", sa.BigInteger(), nullable=False, server_default="0"),
        sa.Column("allow_unlimited_days", sa.Boolean(), nullable=False, server_default=sa.false()),
        sa.Column("min_unlimited_days_price", sa.BigInteger(), nullable=False, server_default="0"),
        sa.Column("allowed_gateways", sa.JSON(), nullable=False),
        sa.Column("allow_trials", sa.Boolean(), nullable=False, server_default=sa.false()),
        sa.Column("trial_max_gb", sa.Integer(), nullable=False, server_default="1"),
        sa.Column("trial_max_days", sa.Integer(), nullable=False, server_default="1"),
        sa.Column("trial_max_daily", sa.Integer(), nullable=False, server_default="10"),
        sa.Column("trial_ratio_min_trials", sa.Integer(), nullable=False, server_default="20"),
        sa.Column("trial_ratio_max_per_sale", sa.Integer(), nullable=False, server_default="15"),
        sa.Column("trial_auto_paused", sa.Boolean(), nullable=False, server_default=sa.false()),
        sa.Column("allow_discounts", sa.Boolean(), nullable=False, server_default=sa.false()),
        sa.Column("max_active_services", sa.Integer(), nullable=False, server_default="0"),
        sa.Column("daily_gb_cap", sa.Integer(), nullable=False, server_default="0"),
        sa.Column("watermark_text", sa.String(length=200), nullable=False, server_default=""),
        sa.Column("panel_quota_warn_pct", sa.Integer(), nullable=False, server_default="80"),
        sa.Column("panel_quota_warned_at", sa.DateTime(timezone=True), nullable=True),
        sa.Column("hold_sales", sa.Boolean(), nullable=False, server_default=sa.false()),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False, server_default=sa.func.now()),
        sa.Column("updated_at", sa.DateTime(timezone=True), nullable=False, server_default=sa.func.now()),
    )
    op.create_index("ix_partner_bot_configs_parent_shop_id", "partner_bot_configs", ["parent_shop_id"])
    op.create_index("ix_partner_bot_configs_customer_id", "partner_bot_configs", ["customer_id"])
    op.create_index("ix_partner_bot_configs_shop_id", "partner_bot_configs", ["shop_id"], unique=True)
    op.create_index("ix_partner_bot_configs_preset_id", "partner_bot_configs", ["preset_id"])

    op.create_table(
        "partner_panel_bindings",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column(
            "parent_panel_id",
            sa.BigInteger(),
            sa.ForeignKey("panels.id", ondelete="RESTRICT"),
            nullable=False,
        ),
        sa.Column(
            "child_panel_id", sa.BigInteger(), sa.ForeignKey("panels.id", ondelete="SET NULL"), nullable=True
        ),
        sa.Column("provision_mode", sa.String(length=24), nullable=False, server_default="auto_admin"),
        sa.Column("panel_admin_username", sa.String(length=96), nullable=True),
        sa.Column("role_id", sa.Integer(), nullable=True),
        sa.Column("allowed_group_ids", sa.JSON(), nullable=False),
        sa.Column("min_price_per_gb_override", sa.BigInteger(), nullable=True),
        sa.Column("min_price_per_day_override", sa.BigInteger(), nullable=True),
        sa.Column("data_limit_bytes", sa.BigInteger(), nullable=False, server_default="0"),
        sa.Column("max_users", sa.Integer(), nullable=True),
        sa.Column("is_active", sa.Boolean(), nullable=False, server_default=sa.true()),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False, server_default=sa.func.now()),
        sa.Column("updated_at", sa.DateTime(timezone=True), nullable=False, server_default=sa.func.now()),
        sa.UniqueConstraint("shop_id", "parent_panel_id", name="uq_partner_panel_binding"),
    )
    op.create_index("ix_partner_panel_bindings_shop_id", "partner_panel_bindings", ["shop_id"])
    op.create_index(
        "ix_partner_panel_bindings_parent_panel_id", "partner_panel_bindings", ["parent_panel_id"]
    )
    op.create_index("ix_partner_panel_bindings_child_panel_id", "partner_panel_bindings", ["child_panel_id"])

    op.create_table(
        "partner_order_ledger",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column(
            "parent_shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column(
            "order_id", sa.BigInteger(), sa.ForeignKey("orders.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column(
            "panel_id", sa.BigInteger(), sa.ForeignKey("panels.id", ondelete="SET NULL"), nullable=True
        ),
        sa.Column("order_kind", sa.String(length=24), nullable=False, server_default="purchase"),
        sa.Column("sale_amount", sa.BigInteger(), nullable=False, server_default="0"),
        sa.Column("floor_cost", sa.BigInteger(), nullable=False, server_default="0"),
        sa.Column("data_gb", sa.Integer(), nullable=False, server_default="0"),
        sa.Column("days", sa.Integer(), nullable=False, server_default="0"),
        sa.Column("commission_mode", sa.String(length=16), nullable=False, server_default="percent"),
        sa.Column("commission_percent", sa.Integer(), nullable=False, server_default="0"),
        sa.Column("partner_share", sa.BigInteger(), nullable=False, server_default="0"),
        sa.Column("matures_at", sa.DateTime(timezone=True), nullable=False, server_default=sa.func.now()),
        sa.Column("status", sa.String(length=16), nullable=False, server_default="earned"),
        sa.Column("reversed_at", sa.DateTime(timezone=True), nullable=True),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False, server_default=sa.func.now()),
    )
    op.create_index("ix_partner_ledger_shop_status", "partner_order_ledger", ["shop_id", "status"])
    op.create_index("ix_partner_order_ledger_parent_shop_id", "partner_order_ledger", ["parent_shop_id"])
    op.create_index("ix_partner_order_ledger_shop_id", "partner_order_ledger", ["shop_id"])
    op.create_index("ix_partner_order_ledger_order_id", "partner_order_ledger", ["order_id"], unique=True)

    op.create_table(
        "partner_payouts",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column(
            "parent_shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column("amount", sa.BigInteger(), nullable=False),
        sa.Column("method", sa.String(length=24), nullable=False, server_default="manual"),
        sa.Column("reference", sa.String(length=128), nullable=False, server_default=""),
        sa.Column("note", sa.Text(), nullable=False, server_default=""),
        sa.Column("staff_id", sa.BigInteger(), sa.ForeignKey("staff.id", ondelete="SET NULL"), nullable=True),
        sa.Column("paid_at", sa.DateTime(timezone=True), nullable=False, server_default=sa.func.now()),
    )
    op.create_index("ix_partner_payouts_shop_paid", "partner_payouts", ["shop_id", "paid_at"])
    op.create_index("ix_partner_payouts_parent_shop_id", "partner_payouts", ["parent_shop_id"])
    op.create_index("ix_partner_payouts_shop_id", "partner_payouts", ["shop_id"])

    op.create_table(
        "partner_payout_requests",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column(
            "parent_shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column(
            "customer_id", sa.BigInteger(), sa.ForeignKey("customers.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column("amount", sa.BigInteger(), nullable=False),
        sa.Column("method", sa.String(length=24), nullable=False, server_default="card"),
        sa.Column("destination", sa.String(length=160), nullable=False, server_default=""),
        sa.Column("holder_name", sa.String(length=96), nullable=False, server_default=""),
        sa.Column("status", sa.String(length=16), nullable=False, server_default="pending"),
        sa.Column("reference", sa.String(length=128), nullable=False, server_default=""),
        sa.Column("admin_note", sa.Text(), nullable=False, server_default=""),
        sa.Column(
            "payout_id",
            sa.BigInteger(),
            sa.ForeignKey("partner_payouts.id", ondelete="SET NULL"),
            nullable=True,
        ),
        sa.Column(
            "reviewed_by_staff_id",
            sa.BigInteger(),
            sa.ForeignKey("staff.id", ondelete="SET NULL"),
            nullable=True,
        ),
        sa.Column("reviewed_at", sa.DateTime(timezone=True), nullable=True),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False, server_default=sa.func.now()),
    )
    op.create_index(
        "ix_partner_payout_requests_parent_shop_id", "partner_payout_requests", ["parent_shop_id"]
    )
    op.create_index(
        "ix_partner_payout_req_parent_status", "partner_payout_requests", ["parent_shop_id", "status"]
    )
    op.create_index("ix_partner_payout_requests_shop_id", "partner_payout_requests", ["shop_id"])
    op.create_index("ix_partner_payout_requests_customer_id", "partner_payout_requests", ["customer_id"])

    op.create_table(
        "partner_applications",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column(
            "parent_shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column(
            "customer_id", sa.BigInteger(), sa.ForeignKey("customers.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column("status", sa.String(length=20), nullable=False, server_default="pending"),
        sa.Column("contact_info", sa.String(length=160), nullable=False, server_default=""),
        sa.Column("channel_or_brand", sa.String(length=160), nullable=False, server_default=""),
        sa.Column("expected_monthly_sales", sa.String(length=96), nullable=False, server_default=""),
        sa.Column("note", sa.Text(), nullable=False, server_default=""),
        sa.Column(
            "preset_id",
            sa.BigInteger(),
            sa.ForeignKey("partner_presets.id", ondelete="SET NULL"),
            nullable=True,
        ),
        sa.Column("approved_config", sa.JSON(), nullable=False),
        sa.Column(
            "created_shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="SET NULL"), nullable=True
        ),
        sa.Column(
            "reviewed_by_staff_id",
            sa.BigInteger(),
            sa.ForeignKey("staff.id", ondelete="SET NULL"),
            nullable=True,
        ),
        sa.Column("admin_note", sa.Text(), nullable=False, server_default=""),
        sa.Column("reviewed_at", sa.DateTime(timezone=True), nullable=True),
        sa.Column("completed_at", sa.DateTime(timezone=True), nullable=True),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False, server_default=sa.func.now()),
        sa.Column("updated_at", sa.DateTime(timezone=True), nullable=False, server_default=sa.func.now()),
    )
    op.create_index("ix_partner_applications_parent_shop_id", "partner_applications", ["parent_shop_id"])
    op.create_index("ix_partner_app_parent_status", "partner_applications", ["parent_shop_id", "status"])
    op.create_index("ix_partner_applications_customer_id", "partner_applications", ["customer_id"])

    op.create_table(
        "partner_tickets",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column(
            "parent_shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column(
            "customer_id", sa.BigInteger(), sa.ForeignKey("customers.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column("subject", sa.String(length=140), nullable=False),
        sa.Column("priority", sa.String(length=16), nullable=False, server_default="high"),
        sa.Column("status", sa.String(length=16), nullable=False, server_default="open"),
        sa.Column("related_order_id", sa.Integer(), nullable=True),
        sa.Column("related_service_id", sa.Integer(), nullable=True),
        sa.Column("closed_at", sa.DateTime(timezone=True), nullable=True),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False, server_default=sa.func.now()),
        sa.Column("updated_at", sa.DateTime(timezone=True), nullable=False, server_default=sa.func.now()),
    )
    op.create_index("ix_partner_tickets_parent_shop_id", "partner_tickets", ["parent_shop_id"])
    op.create_index("ix_partner_tickets_parent_status", "partner_tickets", ["parent_shop_id", "status"])
    op.create_index("ix_partner_tickets_shop_id", "partner_tickets", ["shop_id"])
    op.create_index("ix_partner_tickets_customer_id", "partner_tickets", ["customer_id"])

    op.create_table(
        "partner_ticket_messages",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column(
            "ticket_id",
            sa.BigInteger(),
            sa.ForeignKey("partner_tickets.id", ondelete="CASCADE"),
            nullable=False,
        ),
        sa.Column("author_type", sa.String(length=16), nullable=False),
        sa.Column("author_id", sa.Integer(), nullable=True),
        sa.Column("body", sa.Text(), nullable=False),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False, server_default=sa.func.now()),
    )
    op.create_index("ix_partner_ticket_messages_ticket_id", "partner_ticket_messages", ["ticket_id"])


def downgrade() -> None:
    op.drop_table("partner_ticket_messages")
    op.drop_table("partner_tickets")
    op.drop_table("partner_applications")
    op.drop_table("partner_payout_requests")
    op.drop_table("partner_payouts")
    op.drop_table("partner_order_ledger")
    op.drop_table("partner_panel_bindings")
    op.drop_table("partner_bot_configs")
    op.drop_table("partner_presets")
    op.drop_constraint("fk_shops_own_owner_customer_id", "shops", type_="foreignkey")
    op.drop_column("shops", "own_owner_customer_id")
    op.drop_column("shops", "own_mode")
