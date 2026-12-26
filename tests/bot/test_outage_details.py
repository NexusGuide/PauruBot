import pytest
from pydantic import ValidationError
from sqlalchemy import select

from paurubot.api.routes.foxima import DisputeCreateBody
from paurubot.bot.routers.foxima import FoximaCb
from paurubot.db.models import Customer
from paurubot.db.models.foxima import ServiceDispute
from paurubot.foxima.outages import OPERATORS, PROVINCES
from tests.bot.test_admin_users import env, service  # noqa: F401
from tests.fakes.telegram import callback_update, message_update


def test_optional_networks() -> None:
    assert DisputeCreateBody(message="old").operators == []
    assert len(set(PROVINCES)) == 31
    assert DisputeCreateBody(message="abc", operators=[OPERATORS[0]] * 2).operators == OPERATORS[:1]
    with pytest.raises(ValidationError):
        DisputeCreateBody(message="abc", province="unknown")
    with pytest.raises(ValidationError):
        DisputeCreateBody(message="abc", operators=["unknown"])


@pytest.mark.parametrize("pick", ["networkDone", "pick0", "pickSkip", "pick100"])
async def test_outage_flow(session, env, monkeypatch, pick):  # type: ignore[no-untyped-def]  # noqa: F811
    from unittest.mock import AsyncMock

    monkeypatch.setattr(
        "paurubot.provisioning.lifecycle.links", AsyncMock(return_value=["vless://secret@example.com"] * 101)
    )
    svc = await service(session, env)
    svc.subscription_url = "https://example.com/sub"
    customer = await session.get(Customer, svc.customer_id)
    uid = customer.telegram_id
    await session.commit()
    send = env["send"]
    ctx = env["dp"].fsm.get_context(bot=env["bot"], chat_id=uid, user_id=uid)
    await send(callback_update(uid, FoximaCb(action="dispute", id=svc.id).pack()))
    prompt = (await ctx.get_data())["prompt"]
    end = ["configs", "pick99", pick] if pick != "networkDone" else [pick]
    if pick == "pickSkip":
        end = ["configs", "backNetworks", "configs", "pickSkip"]
    if pick == "pick100":
        end = ["configs", "pick100"] + ["pickNext"] * 10 + ["pick0", "pick100"]
    for action in ("region7", "network0", "network1", "network2", "network1", *end):
        update = callback_update(uid, FoximaCb(action=action, id=svc.id).pack())
        object.__setattr__(update.callback_query.message, "message_id", prompt)
        await send(update)
        assert "secret" not in str(await ctx.get_data())
    if pick == "pick0":
        await send(message_update(uid, "z" * 2000))
        assert (await ctx.get_data())["config"] == "#1 vless"
    await send(message_update(uid, "x"))
    await send(message_update(uid, "no connection"))
    row = await session.scalar(select(ServiceDispute).where(ServiceDispute.service_id == svc.id))
    assert (
        row.message
        == ("[#1 vless]\n" if pick == "pick0" else "[#101 vless]\n" if pick == "pick100" else "")
        + "no connection"
    )
    assert row.province == "تهران"
    assert row.operators == [OPERATORS[0], OPERATORS[2]]
