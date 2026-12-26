"""Track first entry approval per customer."""

import sqlalchemy as sa
from alembic import op

revision = "0060_customer_admission"
down_revision = "0059_wheel_delivery"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.add_column("customers", sa.Column("admission", sa.JSON(), nullable=True))


def downgrade() -> None:
    op.drop_column("customers", "admission")
