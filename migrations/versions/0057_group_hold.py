"""Persist service identity and pre-hold state across bulk suspension jobs."""

import sqlalchemy as sa
from alembic import op

revision = "0057_group_hold"
down_revision = "0056_partner_gateway_overrides"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.add_column("services", sa.Column("group_hold", sa.JSON(), nullable=True))


def downgrade() -> None:
    op.drop_column("services", "group_hold")
