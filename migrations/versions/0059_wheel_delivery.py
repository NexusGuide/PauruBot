"""Store the wheel award and delivery order."""

import sqlalchemy as sa
from alembic import op

revision = "0059_wheel_delivery"
down_revision = "0058_emergency_review"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.add_column("wheel_spins", sa.Column("delivery", sa.JSON(), nullable=True))


def downgrade() -> None:
    op.drop_column("wheel_spins", "delivery")
