"""Add Foxima full-parity extension tables.

Revision ID: 0052_foxima_full_parity
Revises: 0051_trial_per_panel
Create Date: 2026-11-28 00:00:00+00:00
"""

from __future__ import annotations

import sqlalchemy as sa
from alembic import op

revision = "0052_foxima_full_parity"
down_revision = "0051_trial_per_panel"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.create_table(
        "config_file_rules",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column("panel_id", sa.BigInteger(), sa.ForeignKey("panels.id", ondelete="CASCADE"), nullable=True),
        sa.Column("target_key", sa.String(160), nullable=False, server_default="*"),
        sa.Column("filename_template", sa.String(160), nullable=False, server_default="{username}"),
        sa.Column("extension", sa.String(16), nullable=False, server_default="txt"),
        sa.Column("caption_template", sa.Text(), nullable=False, server_default=""),
        sa.Column("is_active", sa.Boolean(), nullable=False, server_default=sa.true()),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("updated_at", sa.DateTime(timezone=True), nullable=False),
    )
    op.create_index("ix_config_file_rules_shop_panel", "config_file_rules", ["shop_id", "panel_id"])

    op.create_table(
        "national_shelves",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column("name", sa.String(120), nullable=False),
        sa.Column(
            "source_panel_id", sa.BigInteger(), sa.ForeignKey("panels.id", ondelete="SET NULL"), nullable=True
        ),
        sa.Column("description", sa.String(300), nullable=False, server_default=""),
        sa.Column("is_active", sa.Boolean(), nullable=False, server_default=sa.true()),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("updated_at", sa.DateTime(timezone=True), nullable=False),
        sa.UniqueConstraint("shop_id", "name", name="uq_national_shelves_shop_name"),
    )

    op.create_table(
        "national_shelf_maps",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column(
            "shelf_id",
            sa.BigInteger(),
            sa.ForeignKey("national_shelves.id", ondelete="CASCADE"),
            nullable=False,
        ),
        sa.Column(
            "source_panel_id", sa.BigInteger(), sa.ForeignKey("panels.id", ondelete="SET NULL"), nullable=True
        ),
        sa.Column(
            "category_id", sa.BigInteger(), sa.ForeignKey("categories.id", ondelete="SET NULL"), nullable=True
        ),
        sa.Column("category_name", sa.String(120), nullable=False, server_default=""),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
    )
    op.create_index(
        "ix_national_shelf_maps_shop_source",
        "national_shelf_maps",
        ["shop_id", "source_panel_id", "category_id"],
    )

    op.create_table(
        "national_shelf_items",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column(
            "shelf_id",
            sa.BigInteger(),
            sa.ForeignKey("national_shelves.id", ondelete="CASCADE"),
            nullable=False,
        ),
        sa.Column("payload", sa.Text(), nullable=False),
        sa.Column("label", sa.String(160), nullable=False, server_default=""),
        sa.Column("status", sa.String(24), nullable=False, server_default="available"),
        sa.Column(
            "assigned_customer_id",
            sa.BigInteger(),
            sa.ForeignKey("customers.id", ondelete="SET NULL"),
            nullable=True,
        ),
        sa.Column("delivered_at", sa.DateTime(timezone=True), nullable=True),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("updated_at", sa.DateTime(timezone=True), nullable=False),
    )
    op.create_index("ix_national_shelf_items_shelf_status", "national_shelf_items", ["shelf_id", "status"])

    op.create_table(
        "service_customer_notes",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column(
            "service_id", sa.BigInteger(), sa.ForeignKey("services.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column(
            "customer_id", sa.BigInteger(), sa.ForeignKey("customers.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column("note", sa.String(500), nullable=False, server_default=""),
        sa.Column("previous_note", sa.String(500), nullable=False, server_default=""),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("updated_at", sa.DateTime(timezone=True), nullable=False),
        sa.UniqueConstraint("service_id", name="uq_service_customer_notes_service"),
    )

    op.create_table(
        "service_disputes",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column(
            "service_id", sa.BigInteger(), sa.ForeignKey("services.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column(
            "customer_id", sa.BigInteger(), sa.ForeignKey("customers.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column("category", sa.String(48), nullable=False, server_default="connection"),
        sa.Column("message", sa.Text(), nullable=False),
        sa.Column("status", sa.String(24), nullable=False, server_default="open"),
        sa.Column("staff_reply", sa.Text(), nullable=False, server_default=""),
        sa.Column(
            "resolved_by_staff_id",
            sa.BigInteger(),
            sa.ForeignKey("staff.id", ondelete="SET NULL"),
            nullable=True,
        ),
        sa.Column("resolved_at", sa.DateTime(timezone=True), nullable=True),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("updated_at", sa.DateTime(timezone=True), nullable=False),
    )
    op.create_index("ix_service_disputes_shop_status", "service_disputes", ["shop_id", "status"])

    op.create_table(
        "test_account_user_overrides",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column(
            "customer_id", sa.BigInteger(), sa.ForeignKey("customers.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column("panel_id", sa.BigInteger(), sa.ForeignKey("panels.id", ondelete="CASCADE"), nullable=True),
        sa.Column("max_trials", sa.Integer(), nullable=False, server_default="1"),
        sa.Column("blocked", sa.Boolean(), nullable=False, server_default=sa.false()),
        sa.Column("note", sa.String(240), nullable=False, server_default=""),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("updated_at", sa.DateTime(timezone=True), nullable=False),
        sa.UniqueConstraint("shop_id", "customer_id", "panel_id", name="uq_test_override_scope"),
    )

    op.create_table(
        "section_media",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column("section_id", sa.String(32), nullable=False),
        sa.Column("media_type", sa.String(24), nullable=False, server_default="photo"),
        sa.Column("file_id", sa.String(255), nullable=False, server_default=""),
        sa.Column("caption", sa.Text(), nullable=False, server_default=""),
        sa.Column("is_active", sa.Boolean(), nullable=False, server_default=sa.true()),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("updated_at", sa.DateTime(timezone=True), nullable=False),
        sa.UniqueConstraint("shop_id", "section_id", name="uq_section_media_shop_section"),
    )

    op.create_table(
        "card_access_rules",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column("card_number", sa.String(32), nullable=False),
        sa.Column(
            "customer_id", sa.BigInteger(), sa.ForeignKey("customers.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column("rule_kind", sa.String(24), nullable=False),
        sa.Column("note", sa.String(240), nullable=False, server_default=""),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("updated_at", sa.DateTime(timezone=True), nullable=False),
    )
    op.create_index("ix_card_access_rules_shop_kind", "card_access_rules", ["shop_id", "rule_kind"])

    op.create_table(
        "crypto_hash_claims",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column(
            "payment_id", sa.BigInteger(), sa.ForeignKey("payments.id", ondelete="SET NULL"), nullable=True
        ),
        sa.Column(
            "customer_id", sa.BigInteger(), sa.ForeignKey("customers.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column("network", sa.String(24), nullable=False),
        sa.Column("chain", sa.String(16), nullable=False),
        sa.Column("tx_hash", sa.String(128), nullable=False),
        sa.Column("sender_address", sa.String(128), nullable=False, server_default=""),
        sa.Column("receipt_file_id", sa.String(255), nullable=False, server_default=""),
        sa.Column("expected_units", sa.BigInteger(), nullable=False, server_default="0"),
        sa.Column("received_units", sa.BigInteger(), nullable=False, server_default="0"),
        sa.Column("status", sa.String(24), nullable=False, server_default="pending"),
        sa.Column("detail", sa.String(240), nullable=False, server_default=""),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("updated_at", sa.DateTime(timezone=True), nullable=False),
        sa.UniqueConstraint("chain", "tx_hash", name="uq_crypto_hash_claims_chain_hash"),
    )
    op.create_index("ix_crypto_hash_claims_shop_status", "crypto_hash_claims", ["shop_id", "status"])

    op.create_table(
        "tronado_dispute_events",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column(
            "payment_id", sa.BigInteger(), sa.ForeignKey("payments.id", ondelete="SET NULL"), nullable=True
        ),
        sa.Column("dispute_id", sa.String(96), nullable=False),
        sa.Column("event_id", sa.String(128), nullable=False),
        sa.Column("status", sa.String(32), nullable=False, server_default="open"),
        sa.Column("payload", sa.JSON(), nullable=False),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
        sa.UniqueConstraint("event_id", name="uq_tronado_dispute_event_id"),
    )
    op.create_index("ix_tronado_dispute_shop_dispute", "tronado_dispute_events", ["shop_id", "dispute_id"])

    op.create_table(
        "temporary_bot_texts",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column("lang", sa.String(8), nullable=False, server_default="fa"),
        sa.Column("text_key", sa.String(96), nullable=False),
        sa.Column("original_value", sa.Text(), nullable=False, server_default=""),
        sa.Column("temporary_value", sa.Text(), nullable=False),
        sa.Column("expires_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column(
            "created_by_staff_id",
            sa.BigInteger(),
            sa.ForeignKey("staff.id", ondelete="SET NULL"),
            nullable=True,
        ),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("updated_at", sa.DateTime(timezone=True), nullable=False),
        sa.UniqueConstraint("shop_id", "lang", "text_key", name="uq_temp_bot_texts_key"),
    )
    op.create_index("ix_temporary_bot_texts_expires_at", "temporary_bot_texts", ["expires_at"])

    op.create_table(
        "ui_decor_messages",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column("telegram_id", sa.BigInteger(), nullable=False),
        sa.Column("message_id", sa.BigInteger(), nullable=False),
        sa.Column("kind", sa.String(32), nullable=False, server_default="banner"),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
    )
    op.create_index("ix_ui_decor_shop_tg", "ui_decor_messages", ["shop_id", "telegram_id"])

    op.create_table(
        "client_telemetry_events",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column(
            "customer_id", sa.BigInteger(), sa.ForeignKey("customers.id", ondelete="SET NULL"), nullable=True
        ),
        sa.Column("kind", sa.String(24), nullable=False, server_default="ui_action"),
        sa.Column("action", sa.String(96), nullable=False, server_default=""),
        sa.Column("screen", sa.String(64), nullable=False, server_default=""),
        sa.Column("detail", sa.JSON(), nullable=False),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
    )
    op.create_index("ix_client_telemetry_shop_kind", "client_telemetry_events", ["shop_id", "kind"])

    op.create_table(
        "public_trust_queue",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column("event_kind", sa.String(32), nullable=False),
        sa.Column("text", sa.Text(), nullable=False),
        sa.Column("cta_label", sa.String(64), nullable=False, server_default=""),
        sa.Column("cta_url", sa.String(255), nullable=False, server_default=""),
        sa.Column("status", sa.String(16), nullable=False, server_default="pending"),
        sa.Column("sent_at", sa.DateTime(timezone=True), nullable=True),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
    )
    op.create_index("ix_public_trust_queue_status", "public_trust_queue", ["shop_id", "status"])


def downgrade() -> None:
    for table in (
        "public_trust_queue",
        "client_telemetry_events",
        "ui_decor_messages",
        "temporary_bot_texts",
        "tronado_dispute_events",
        "crypto_hash_claims",
        "card_access_rules",
        "section_media",
        "test_account_user_overrides",
        "service_disputes",
        "service_customer_notes",
        "national_shelf_items",
        "national_shelf_maps",
        "national_shelves",
        "config_file_rules",
    ):
        op.drop_table(table)
