from datetime import timedelta

from paurubot.core.rebates import eligible
from tests.unit.test_rebates import paid


async def test_range(session):  # type: ignore[no-untyped-def]
    c, o = await paid(session)
    for days in (0, 1, 2, 3, 4):
        o.completed_at = c.created_at + timedelta(days=days)
        assert await eligible(session, c, o, {"rebate_min_days": 1, "rebate_max_days": 3}) == (1 <= days <= 3)
