"""Widen three foreign keys that were created as INTEGER but reference BIGINT ids.

Revision ID: 0055_bigint_fks
Revises: 0054_card_sms_deposits
Create Date: 2026-11-29
"""

from __future__ import annotations

import sqlalchemy as sa
from alembic import op

revision = "0055_bigint_fks"
down_revision = "0054_card_sms_deposits"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.alter_column("account_plans", "category_id", type_=sa.BigInteger(), existing_nullable=True)
    op.alter_column("plans", "national_stock_plan_id", type_=sa.BigInteger(), existing_nullable=True)
    op.alter_column("shops", "own_account_id", type_=sa.BigInteger(), existing_nullable=True)


def downgrade() -> None:
    op.alter_column("shops", "own_account_id", type_=sa.Integer(), existing_nullable=True)
    op.alter_column("plans", "national_stock_plan_id", type_=sa.Integer(), existing_nullable=True)
    op.alter_column("account_plans", "category_id", type_=sa.Integer(), existing_nullable=True)
