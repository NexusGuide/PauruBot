"""Join service, club, support and credit histories

Revision ID: 0061_release062
Revises: 0057_club, 0057_group_hold, 0057_monthly_credit, 0059_broadcast_recipients, 0060_customer_admission
Create Date: 2026-12-26 19:39:46.629891
"""

from __future__ import annotations

import paurubot.db.base  # noqa: F401

revision = "0061_release062"
down_revision = (
    "0057_club",
    "0057_group_hold",
    "0057_monthly_credit",
    "0059_broadcast_recipients",
    "0060_customer_admission",
)
branch_labels = None
depends_on = None


def upgrade() -> None:
    pass


def downgrade() -> None:
    pass
