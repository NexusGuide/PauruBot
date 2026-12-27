"""Card SMS deposits that matched no open payment (Forapp-style review queue).

Revision ID: 0054_card_sms_deposits
Revises: 0053_partner_own_bots
Create Date: 2026-11-29
"""

from __future__ import annotations

import sqlalchemy as sa
from alembic import op

revision = "0054_card_sms_deposits"
down_revision = "0053_partner_own_bots"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.create_table(
        "card_sms_deposits",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column(
            "shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column("fingerprint", sa.String(length=64), nullable=False),
        sa.Column("amount_rial", sa.BigInteger(), nullable=False, server_default="0"),
        sa.Column("text", sa.Text(), nullable=False, server_default=""),
        sa.Column("status", sa.String(length=16), nullable=False, server_default="pending"),
        sa.Column(
            "payment_id",
            sa.BigInteger(),
            sa.ForeignKey("payments.id", ondelete="SET NULL"),
            nullable=True,
        ),
        sa.Column("note", sa.String(length=240), nullable=False, server_default=""),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("updated_at", sa.DateTime(timezone=True), nullable=False),
        sa.UniqueConstraint("shop_id", "fingerprint", name="uq_card_sms_deposit_fingerprint"),
    )
    op.create_index("ix_card_sms_deposits_shop_status", "card_sms_deposits", ["shop_id", "status"])


def downgrade() -> None:
    op.drop_table("card_sms_deposits")
