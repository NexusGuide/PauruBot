"""Per-partner gateway credential overrides.

Revision ID: 0056_partner_gateway_overrides
Revises: 0055_bigint_fks
Create Date: 2026-11-29
"""

from __future__ import annotations

import sqlalchemy as sa
from alembic import op

revision = "0056_partner_gateway_overrides"
down_revision = "0055_bigint_fks"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.add_column(
        "partner_bot_configs",
        sa.Column("gateway_overrides", sa.JSON(), nullable=False, server_default=sa.text("'{}'::json")),
    )


def downgrade() -> None:
    op.drop_column("partner_bot_configs", "gateway_overrides")
