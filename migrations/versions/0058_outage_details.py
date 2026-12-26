"""Optional network details on customer outage reports."""

import sqlalchemy as sa
from alembic import op

revision = "0058_outage_details"
down_revision = "0057_ticket_closed_at"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.add_column("service_disputes", sa.Column("province", sa.String(48), nullable=True))
    op.add_column("service_disputes", sa.Column("operators", sa.JSON(), nullable=True))


def downgrade() -> None:
    op.drop_column("service_disputes", "operators")
    op.drop_column("service_disputes", "province")
