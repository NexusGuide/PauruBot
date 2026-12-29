"""Measure local Telegram keyboard construction with a matching PyO3 extension."""

from statistics import median
from timeit import repeat
from types import SimpleNamespace
from unittest.mock import patch

from paurubot import _pauru
from paurubot.bot import callbacks, keyboards
from paurubot.i18n import Texts


def measure():
    t = Texts("fa")
    service = SimpleNamespace(id=7, panel=None, is_trial=False, volume_muted=False)
    payload = callbacks.Svc(action="renew", id=7)

    def wrong_prefix():
        try:
            callbacks.Svc.unpack("w:home:0:0")
        except (TypeError, ValueError):
            return
        raise AssertionError("accepted a wallet payload as a service action")

    cases = [
        (
            "service",
            lambda: keyboards.service_kb(
                t, service, extras=(1, 3), upgrade=True, move=True, card=True, cancel=True, auto=True
            ),
            100,
        ),
        (
            "checkout",
            lambda: keyboards.checkout_kb(
                t, order_id=7, can_wallet=True, methods=["card", "bbc"], discount=True, bulk_plan=1
            ),
            300,
        ),
        ("pack", payload.pack, 5000),
        ("unpack", lambda: callbacks.Svc.unpack("s:renew:7:0:0"), 5000),
        ("wrong prefix", wrong_prefix, 5000),
    ]
    print("Median microseconds per call      Python      PyO3")
    for name, run, n in cases:
        results = [[], []]
        for round_id in range(7):
            for i in (round_id % 2, 1 - round_id % 2):
                extension = (None, _pauru)[i]
                with (
                    patch.object(callbacks, "native", extension),
                    patch.object(keyboards, "native", extension),
                ):
                    run()
                    results[i].append(repeat(run, number=n, repeat=1)[0] * 1e6 / n)
        print(f"{name:30} {median(results[0]):9.2f} {median(results[1]):9.2f}")


if __name__ == "__main__":
    measure()
