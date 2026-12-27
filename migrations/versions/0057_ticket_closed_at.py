"""Track closure time separately from edits and internal notes."""

import sqlalchemy as sa
from alembic import op

revision = "0057_ticket_closed_at"
down_revision = "0056_partner_gateway_overrides"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.add_column("tickets", sa.Column("closed_at", sa.DateTime(timezone=True), nullable=True))


def downgrade() -> None:
    op.drop_column("tickets", "closed_at")
