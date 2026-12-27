"""Failure reasons and frozen broadcast retry audiences."""

import sqlalchemy as sa
from alembic import op

revision = "0059_broadcast_recipients"
down_revision = "0058_outage_details"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.add_column(
        "customers",
        sa.Column("broadcast_unreachable", sa.Boolean(), nullable=False, server_default=sa.false()),
    )
    op.create_table(
        "broadcast_recipients",
        sa.Column(
            "broadcast_id",
            sa.BigInteger(),
            sa.ForeignKey("broadcasts.id", ondelete="CASCADE"),
            primary_key=True,
        ),
        sa.Column(
            "customer_id",
            sa.BigInteger(),
            sa.ForeignKey("customers.id", ondelete="CASCADE"),
            primary_key=True,
        ),
        sa.Column("reason", sa.String(16), nullable=False),
    )


def downgrade() -> None:
    op.drop_column("customers", "broadcast_unreachable")
    op.drop_table("broadcast_recipients")
