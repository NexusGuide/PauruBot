"""Month-end credit statements for metered resellers."""

import sqlalchemy as sa
from alembic import op

revision = "0057_monthly_credit"
down_revision = "0056_partner_gateway_overrides"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.create_table(
        "credit_months",
        sa.Column("id", sa.BigInteger(), primary_key=True),
        sa.Column(
            "profile_id",
            sa.BigInteger(),
            sa.ForeignKey("reseller_profiles.id", ondelete="CASCADE"),
            nullable=False,
        ),
        sa.Column("cutoff", sa.DateTime(timezone=True), nullable=False),
        sa.Column("due", sa.DateTime(timezone=True), nullable=False),
        sa.Column("amount", sa.BigInteger(), nullable=False),
        sa.Column("remaining", sa.BigInteger(), nullable=False),
        sa.Column("noticed", sa.Integer(), nullable=False),
        sa.UniqueConstraint("profile_id", "cutoff", name="uq_credit_month"),
    )


def downgrade() -> None:
    op.drop_table("credit_months")
