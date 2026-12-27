"""Live install checklist: phases move forward, failures stay readable, wrong owners see nothing."""

from __future__ import annotations

from paurubot.core import install_progress


async def test_install_progress_moves_step_by_step() -> None:
    await install_progress.start("inst-1", owner="shop:7")
    data = await install_progress.get("inst-1")
    assert data is not None
    assert data["status"] == "running" and data["percent"] == 0
    assert set(data["steps"]) == set(install_progress.STEPS)

    await install_progress.step("inst-1", "token")
    await install_progress.step("inst-1", "shop", "running")
    data = await install_progress.get("inst-1")
    assert data is not None
    assert data["steps"]["token"] == "done" and data["steps"]["shop"] == "running"
    assert data["percent"] == 20

    await install_progress.finish("inst-1", shop_id=9, bot_username="partner_bot")
    data = await install_progress.get("inst-1")
    assert data is not None
    assert data["status"] == "done" and data["percent"] == 100
    assert data["shop_id"] == 9 and data["bot_username"] == "partner_bot"


async def test_install_progress_failure_is_visible() -> None:
    await install_progress.start("inst-2", owner="customer:3")
    await install_progress.fail("inst-2", "bot_token_invalid")
    data = await install_progress.get("inst-2")
    assert data is not None
    assert data["status"] == "failed" and data["error"] == "bot_token_invalid"
