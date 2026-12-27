"""Separate loyalty balances from spendable wallet credit."""

import sqlalchemy as sa
from alembic import op

revision = "0057_club"
down_revision = "0056_partner_gateway_overrides"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.add_column("customers", sa.Column("club_points", sa.BigInteger(), nullable=False, server_default="0"))
    op.add_column("customers", sa.Column("bonus_spins", sa.Integer(), nullable=False, server_default="0"))
    op.add_column("wheel_spins", sa.Column("bonus", sa.Boolean(), nullable=False, server_default="false"))
    op.create_table(
        "club_entries",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column("shop_id", sa.BigInteger(), sa.ForeignKey("shops.id", ondelete="CASCADE"), nullable=False),
        sa.Column(
            "customer_id", sa.BigInteger(), sa.ForeignKey("customers.id", ondelete="CASCADE"), nullable=False
        ),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("delta", sa.BigInteger(), nullable=False),
        sa.Column("balance", sa.BigInteger(), nullable=False),
        sa.Column("event", sa.String(128), nullable=False),
        sa.Column("reason", sa.String(180), nullable=False),
        sa.UniqueConstraint("shop_id", "customer_id", "event"),
    )
    op.create_index("ix_club_history", "club_entries", ["shop_id", "customer_id", "id"])


def downgrade() -> None:
    op.drop_table("club_entries")
    op.drop_column("wheel_spins", "bonus")
    op.drop_column("customers", "bonus_spins")
    op.drop_column("customers", "club_points")
