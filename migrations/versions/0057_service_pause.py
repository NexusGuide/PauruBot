"""Store the durable pause request and remaining seconds."""

import sqlalchemy as sa
from alembic import op

revision = "0057_service_pause"
down_revision = "0056_partner_gateway_overrides"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.add_column("services", sa.Column("pause_state", sa.JSON(), nullable=True))


def downgrade() -> None:
    op.drop_column("services", "pause_state")
