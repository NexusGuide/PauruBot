"""Lucky wheel and lotteries in the bot (GRW-03, GRW-04)."""

from __future__ import annotations

from typing import Any

from aiogram import F, Router
from aiogram.filters import Command
from aiogram.filters.callback_data import CallbackData
from aiogram.fsm.context import FSMContext
from aiogram.types import CallbackQuery, InlineKeyboardMarkup, Message
from aiogram.utils.keyboard import InlineKeyboardBuilder
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from paurubot.bot.utils import Btn, show
from paurubot.core import growth
from paurubot.core.formatting import esc, jdate, money
from paurubot.db.models import Customer, LotteryEntry
from paurubot.i18n import Texts
from paurubot.notifications import log_reports

router = Router(name="growth")
DICE_ANIMATION = 3.5  # seconds Telegram's dice and slot machine take to settle


class Fun(CallbackData, prefix="g"):
    action: str
    id: int = 0


def _prize_text(t: Texts, prize: dict[str, Any]) -> str:
    if prize["kind"] == "points":
        return t("wheel_prize_points", amount=prize["value"])
    if prize["kind"] == "service":
        return t("wheel_service", value=prize["value"])
    if prize["kind"] == "days":
        return t("wheel_days", value=prize["value"])
    if prize["kind"] == "volume":
        return t("wheel_volume", value=prize["value"])
    if prize["kind"] == "wallet":
        return t("wheel_prize_wallet", amount=money(int(prize["value"])))
    if prize["kind"] == "discount":
        return t("wheel_prize_discount", percent=int(prize["value"]))
    if prize["kind"] == "respin":
        return t("wheel_prize_respin", amount=prize["value"])
    return t("wheel_prize_nothing")


def _spin_kb(t: Texts) -> InlineKeyboardMarkup:
    kb = InlineKeyboardBuilder()
    kb.button(text=t("btn_spin"), callback_data=Fun(action="spin"))
    return kb.as_markup()


@router.message(Btn("btn_wheel"))
async def wheel(
    message: Message,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
    state: FSMContext,
) -> None:
    await state.clear()
    if not cfg.get("wheel_enabled"):
        await message.answer(t("wheel_off"))
        return
    style = str(cfg.get("wheel_style") or "wheel")
    if style in growth.DICE_EMOJI:
        # Foxima parity: Telegram's dice or slot machine, for one set prize.
        lines = [t(f"luck_{style}_intro", amount=money(int(cfg.get("wheel_dice_prize") or 0)))]
    else:
        try:
            prizes = growth.validate_prizes(cfg.get("wheel_prizes") or [])
        except growth.GrowthError:
            await message.answer(t("wheel_off"))
            return
        lines = [t("wheel_intro")] + [f"• {esc(p['label'])}" for p in prizes]
    if style == "wheel" and customer.bonus_spins:
        lines.append(t("wheel_bonus_balance", amount=customer.bonus_spins))
    when = await growth.next_spin_at(session, customer, cfg)
    from paurubot.db.base import utcnow

    if when is not None and when > utcnow():
        lines.append(t("wheel_wait", date=jdate(when, with_time=True)))
        await message.answer("\n".join(lines))
        return
    await message.answer("\n".join(lines), reply_markup=_spin_kb(t))


@router.callback_query(Fun.filter(F.action == "spin"))
async def do_spin(
    call: CallbackQuery, session: AsyncSession, customer: Customer, t: Texts, cfg: dict[str, Any]
) -> None:
    style = str(cfg.get("wheel_style") or "wheel")
    try:
        if style in growth.DICE_EMOJI and isinstance(call.message, Message):
            chat = call.message

            async def roll() -> int:
                thrown = await chat.answer_dice(emoji=growth.DICE_EMOJI[style])
                return int(thrown.dice.value) if thrown.dice else 0

            result = await growth.dice_spin(session, customer, cfg, roll=roll)
        else:
            result = await growth.spin(session, customer, cfg)
    except growth.GrowthError as exc:
        await session.rollback()
        if exc.key == "wheel_wait":
            await call.answer(t("wheel_wait", date=jdate(exc.params["at"], with_time=True)), show_alert=True)
        else:
            await call.answer(t(exc.key), show_alert=True)
        return
    await session.commit()
    await call.answer()
    if style in growth.DICE_EMOJI:
        import asyncio

        await asyncio.sleep(DICE_ANIMATION)  # the result after Telegram's animation stops
    text = t("wheel_result", label=esc(result.prize["label"])) + "\n" + _prize_text(t, result.prize)
    if result.prize["kind"] in {"volume", "days"}:
        text += "\n" + t("wheel_how", wid=result.spin_id)
        text += f"\n/wheeltargets {result.spin_id}"
        if cfg.get("wheel_claim_hours"):
            text += "\n" + t("wheel_deadline", hours=cfg["wheel_claim_hours"])
    if result.code:
        text += "\n" + t("wheel_code", code=esc(result.code))
    if customer.bonus_spins and style == "wheel":
        await show(call, text + "\n" + t("wheel_bonus_balance", amount=customer.bonus_spins), _spin_kb(t))
        return
    await show(call, text)


@router.message(Btn("btn_lottery"))
async def lottery(
    message: Message,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
    state: FSMContext,
) -> None:
    await state.clear()
    item = await growth.open_lottery(session, customer.shop_id) if cfg.get("lottery_enabled") else None
    if item is None:
        await message.answer(t("lottery_none"))
        return
    prizes = growth.prize_list(item)
    lines = [
        t("lottery_header", title=esc(item.title)),
        t("lottery_ends", date=jdate(item.ends_at, with_time=True), winners=len(prizes)),
    ]
    if prizes:
        lines.append(t("lottery_prizes_title"))
        for rank, prize in enumerate(prizes, start=1):
            lines.append(
                t(
                    "lottery_prize_row",
                    mark=log_reports.rank_mark(rank),
                    rank=t("lot_rank", rank=rank),
                    prize=log_reports.prize_text(t, prize),
                )
            )
    board = await growth.standings(session, item)
    mine = next((row for row in board if row.customer_id == customer.id), None)
    if item.mode != "join":
        lines.append(t(f"lottery_pick_{item.pick}"))
    if item.mode == "points":
        lines.append(t("lottery_by_points", per=money(item.points_per), points=mine.points if mine else 0))
    elif item.mode == "purchases":
        lines.append(t("lottery_by_purchase", tickets=mine.points if mine else 0))
    if item.board in {"self", "top"} and item.mode != "join":
        if mine is None:
            lines.append(t("lottery_no_rank"))
        else:
            lines.append(t("lottery_my_rank", rank=board.index(mine) + 1, total=len(board)))
    if item.board == "top" and item.mode != "join" and board:
        lines.append(t("lottery_top_title"))
        for rank, row in enumerate(board[: growth.BOARD_TOP], start=1):
            other = await session.get(Customer, row.customer_id)
            name = esc(growth.masked(log_reports.person_name(other).lstrip("@") if other else None))
            lines.append(t("lottery_top_row", mark=log_reports.rank_mark(rank), name=name, points=row.points))
    if item.mode != "join":
        await message.answer("\n".join(lines))
        return
    joined = await session.scalar(
        select(LotteryEntry.id).where(
            LotteryEntry.lottery_id == item.id, LotteryEntry.customer_id == customer.id
        )
    )
    if joined:
        lines.append(t("lottery_joined"))
        await message.answer("\n".join(lines))
        return
    kb = InlineKeyboardBuilder()
    kb.button(text=t("btn_lottery_join"), callback_data=Fun(action="join", id=item.id))
    await message.answer("\n".join(lines), reply_markup=kb.as_markup())


@router.callback_query(Fun.filter(F.action == "join"))
async def join(
    call: CallbackQuery,
    callback_data: Fun,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
) -> None:
    from paurubot.db.models import Lottery

    item = await session.get(Lottery, callback_data.id)
    if item is None or item.shop_id != customer.shop_id or not cfg.get("lottery_enabled"):
        await call.answer(t("lottery_none"), show_alert=True)
        return
    try:
        await growth.join(session, item, customer)
    except growth.GrowthError as exc:
        await call.answer(t(exc.key), show_alert=True)
        return
    await session.commit()
    await call.answer(t("lottery_joined"), show_alert=True)
    await show(call, t("lottery_joined"))


def _wait_text(t: Texts, until: Any) -> str:
    from math import ceil

    from paurubot.db.base import utcnow

    hours, minutes = divmod(max(0, ceil((until - utcnow()).total_seconds() / 60)), 60)
    return t("games_wait", hours=hours, minutes=minutes)


def _games_on(cfg: dict[str, Any]) -> bool:
    return bool(cfg.get("wheel_enabled") and cfg.get("wheel_games_enabled"))


@router.message(Command("games"), F.chat.type == "private")
async def games_menu(
    message: Message,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
    state: FSMContext,
) -> None:
    if not _games_on(cfg):
        await message.answer(t("wheel_off"))
        return
    await state.clear()
    try:
        await growth._check_spin(session, customer, cfg, lock=False)
    except growth.GrowthError as exc:
        await message.answer(_wait_text(t, exc.params["at"]) if exc.key == "wheel_wait" else t(exc.key))
        return
    kb = InlineKeyboardBuilder()
    for game, symbol in growth.GAME_EMOJI.items():
        kb.button(text=f"{symbol} " + t(f"games_{game}"), callback_data=Fun(action="play_" + game))
    kb.adjust(2, 2, 1, 1)
    amount = int(cfg.get("wheel_games_prize") or 0)
    await message.answer(
        t("games_head", amount=money(amount)) if amount else t("games_free"), reply_markup=kb.as_markup()
    )


@router.message(Command("dice"), F.chat.type == "private")
async def quick_dice(
    message: Message,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
    state: FSMContext,
) -> None:
    if _games_on(cfg):
        await state.clear()
    await play_game(message, "dice", session, customer, t, cfg)


HANDS = ("✊", "✋", "✌️")


@router.callback_query(Fun.filter(F.action.startswith("play_")), F.message.chat.type == "private")
async def choose_game(
    call: CallbackQuery,
    callback_data: Fun,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
) -> None:
    game = callback_data.action.removeprefix("play_")
    if not isinstance(call.message, Message) or not _games_on(cfg) or game not in growth.GAME_EMOJI:
        await call.answer(t("wheel_off"), show_alert=True)
        return
    await call.answer()
    if game == "rps" and callback_data.id == 0:
        kb = InlineKeyboardBuilder()
        for index, emoji in enumerate(HANDS, 1):
            kb.button(text=emoji, callback_data=Fun(action="play_rps", id=index))
        await show(call, t("games_hand"), kb.as_markup())
        return
    await play_game(call.message, game, session, customer, t, cfg, callback_data.id - 1)


async def play_game(
    message: Message,
    game: str,
    session: AsyncSession,
    customer: Customer,
    t: Texts,
    cfg: dict[str, Any],
    player: int = -1,
) -> None:
    import secrets

    from aiogram.exceptions import TelegramAPIError

    if not _games_on(cfg):
        await message.answer(t("wheel_off"))
        return
    bot_hand = secrets.randbelow(3)
    score = 0

    async def roll() -> int:
        nonlocal score
        if game == "rps":
            score = growth.hand_result(player, bot_hand)
        else:
            thrown = await message.answer_dice(emoji=growth.GAME_EMOJI[game])
            if not thrown.dice:
                raise growth.GrowthError("games_failed")
            score = thrown.dice.value
        return score

    try:
        result = await growth.dice_spin(session, customer, cfg, roll=roll, game=game)
    except growth.GrowthError as exc:
        await message.answer(_wait_text(t, exc.params["at"]) if exc.key == "wheel_wait" else t(exc.key))
        return
    except TelegramAPIError:
        await message.answer(t("games_failed"))
        return
    when = await growth.next_spin_at(session, customer, cfg)
    await session.commit()
    if game == "rps":
        label = t("games_result", player=HANDS[player], bot=HANDS[bot_hand])
    else:
        import asyncio

        await asyncio.sleep(DICE_ANIMATION)
        label = t("games_score", game=growth.GAME_EMOJI[game], score=score)
    outcome = (
        t("games_draw")
        if game == "rps" and score == 0
        else t("games_win" if growth.dice_wins(game, score) else "games_lose")
    )
    lines = [label, outcome]
    if result.prize["value"]:
        lines.append(t("games_prize", amount=money(result.prize["value"])))
    if when:
        lines.append(_wait_text(t, when))
    await message.answer("\n".join(lines))
