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


async def test_per_key_timers(session, monkeypatch) -> None:  # type: ignore[no-untyped-def]
    from datetime import timedelta

    now = scenarios.utcnow()
    monkeypatch.setattr(scenarios, "utcnow", lambda: now)
    sid = (await factories.shop(session)).id
    args = (session, sid, Actor.system())
    await settings.set_many(session, sid, {"wheel_enabled": True, "trial_enabled": True})
    assert await scenarios.change(
        *args, 5, {"wheel_enabled": False, "trial_enabled": False}, {"trial_enabled": 10}
    )
    await session.flush()
    now += timedelta(minutes=6)
    assert await scenarios.restore(*args, due=True) == {"wheel_enabled": True}
    await session.flush()
    now += timedelta(minutes=5)
    assert await scenarios.restore(*args, due=True) == {"trial_enabled": True}
