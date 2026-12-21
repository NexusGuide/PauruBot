from paurubot.audit.log import Actor
from paurubot.core import scenarios, settings
from tests import factories


async def test_restore(session):  # type: ignore[no-untyped-def]
    sid = (await factories.shop(session)).id
    actor = Actor.system()
    args = (session, sid, actor)
    assert await scenarios.change(*args, 5, {"wheel_enabled": True, "trial_enabled": False})
    assert not await scenarios.change(*args, 5, {"wheel_enabled": False})
    assert await scenarios.restore(*args, due=True) is None
    await settings.set_many(session, sid, {"trial_enabled": True})
    assert await scenarios.restore(*args) == {"wheel_enabled": False}
    assert not (await settings.load(session, sid, fresh=True))["wheel_enabled"]
