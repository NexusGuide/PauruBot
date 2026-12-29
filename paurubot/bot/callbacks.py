"""Callback payload factories. Payloads carry IDs only; handlers re-check ownership on every press."""

from __future__ import annotations

from typing import Self

from aiogram.filters.callback_data import CallbackData

from paurubot.native import core as native


class BotCallback(CallbackData, prefix="_"):
    """Wire codec for this bot's non-null string and integer fields.

    aiogram supplies its usual diagnostics for invalid outbound fields.
    Pydantic still validates every decoded payload before a filter can dispatch.
    """

    def pack(self) -> str:
        if native is not None:
            # Read in schema order without serializing an intermediate model.
            values = [str(getattr(self, name)) for name in type(self).model_fields]
            data = native.kb_pack(self.__prefix__, values)
            if data is not None:
                return str(data)
        return super().pack()

    @classmethod
    def unpack(cls, value: str) -> Self:
        if native is not None:
            fields = cls.model_fields
            parts = native.kb_unpack(cls.__prefix__, value, len(fields))
            if parts is None:
                count = value.count(":")
                if count != len(fields):
                    raise TypeError(
                        f"Callback data {cls.__name__!r} takes {len(fields)} arguments but {count} were given"
                    )
                prefix = value.partition(":")[0]
                raise ValueError(f"Bad prefix ({prefix!r} != {cls.__prefix__!r})")
            return cls(**dict(zip(fields, parts, strict=True)))
        return super().unpack(value)


class Nav(BotCallback, prefix="n"):
    to: str
    arg: int = 0


class Shop(BotCallback, prefix="b"):
    step: str
    loc: int = 0
    cat: int = 0
    plan: int = 0
    svc: int = 0
    kind: str = ""
    n: int = 0


class Pay(BotCallback, prefix="p"):
    method: str
    order: int = 0
    amount: int = 0


class Svc(BotCallback, prefix="s"):
    action: str
    id: int = 0
    page: int = 0
    value: int = 0


class Wallet(BotCallback, prefix="w"):
    action: str
    amount: int = 0
    before: int = 0


class Review(BotCallback, prefix="rv"):
    action: str
    id: int


class Receipt(BotCallback, prefix="rc"):
    """A customer re-sending a card receipt staff sent back for a fix (F-23)."""

    action: str
    id: int


class Ticket(BotCallback, prefix="t"):
    action: str
    id: int = 0
    page: int = 0


class Admin(BotCallback, prefix="a"):
    section: str
    action: str = "show"
    id: int = 0
    page: int = 0


class Lang(BotCallback, prefix="l"):
    code: str


class Rs(BotCallback, prefix="rs"):
    """The reseller's own panel in the bot (TEN-13)."""

    action: str
    id: int = 0
    page: int = 0
    value: int = 0


class Acc(BotCallback, prefix="acc"):
    """Panel admin accounts (TEN-14)."""

    action: str
    id: int = 0
    value: int = 0


class Rb(BotCallback, prefix="rb"):
    """A reseller's own sales bot, built and run from Telegram (TEN-17)."""

    action: str
    id: int = 0
    page: int = 0


class Menu(BotCallback, prefix="mn"):
    """A main-menu button shown inline (BOT-12)."""

    item: str
