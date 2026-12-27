"""Store the current emergency review."""

import sqlalchemy as sa
from alembic import op

revision = "0058_emergency_review"
down_revision = "0057_service_pause"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.add_column("services", sa.Column("emergency_review", sa.JSON(), nullable=True))


def downgrade() -> None:
    op.drop_column("services", "emergency_review")
