"""Index non-empty invitation links for profile counts."""

import sqlalchemy as sa
from alembic import op

revision = "0062_referrer_lookup"
down_revision = "0061_release062"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.create_index(
        "ix_customers_referrer",
        "customers",
        ["referrer_id"],
        postgresql_where=sa.text("referrer_id IS NOT NULL"),
    )


def downgrade() -> None:
    op.drop_index("ix_customers_referrer", table_name="customers")
