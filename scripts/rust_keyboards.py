"""Offline cross-check of Telegram keyboard payloads and registered callback families."""

from contextlib import ExitStack
from itertools import product
from types import SimpleNamespace as Row
from unittest.mock import patch

from paurubot import _pauru
from paurubot.bot import callbacks as cb
from paurubot.bot import keyboards as kb
from paurubot.bot import service_layout as layout
from paurubot.bot.routers.foxima import FoximaCb
from paurubot.bot.routers.growth import Fun
from paurubot.db.models import ServiceStatus, TicketStatus
from paurubot.i18n import Texts

classes = (
    cb.Nav,
    cb.Shop,
    cb.Pay,
    cb.Svc,
    cb.Wallet,
    cb.Review,
    cb.Receipt,
    cb.Ticket,
    cb.Admin,
    cb.Lang,
    cb.Rs,
    cb.Acc,
    cb.Rb,
    cb.Menu,
    FoximaCb,
    Fun,
)


class Trace:
    def __init__(self):
        self.called = set()
        self.families = set()

    def __getattr__(self, key):
        def call(*args):
            result = getattr(_pauru, key)(*args)
            self.called.add(key)
            if key in {"kb_pack", "kb_unpack"} and result is not None:
                self.families.add((key, args[0]))
            return result

        return call


def callbacks():
    for model in classes:
        for i in (0, -5, 1729):
            values = {k: i if field.annotation is int else "پیام" for k, field in model.model_fields.items()}
            value = model(**values)
            packed = value.pack()
            assert model.unpack(packed) == value
            yield packed
            for invalid in ("bad", packed + ":extra", "wrong:" + packed.split(":", 1)[1]):
                try:
                    model.unpack(invalid)
                except (TypeError, ValueError) as exc:
                    yield type(exc)
                else:
                    raise AssertionError((model, invalid))
    for label in ("a:b", "x" * 63, "💬" * 16):
        try:
            cb.Lang(code=label).pack()
        except ValueError:
            yield "invalid"
        else:
            raise AssertionError(label)
    yield cb.Lang(code="x" * 62).pack()


def keyboards(t):
    locations = [Row(id=i, title=f"نام {i}", flag="🇮🇷" if i % 2 else "") for i in range(1, 6)]
    plans = [
        (Row(id=i, title="پلن", button_style=style), 10000 * i)
        for i, style in enumerate(
            ({}, {"style": "success", "emoji_id": "123", "emoji": "🎁", "badge": "new"}, None), 1
        )
    ]
    panel = Row(name="پنل", kind="pasarguard", options={}, national_mode=False)
    services = [
        Row(
            id=i,
            status=status,
            panel=panel,
            label="سرویس" if i % 2 else None,
            panel_username="u",
            data_limit=i,
            remaining_bytes=i,
        )
        for i, status in enumerate(ServiceStatus)
    ]
    yield kb.cancel(t)
    yield kb.share_phone(t)
    yield kb.join(t, [Row(title="btn_buy", url="https://example.org")])
    yield kb.languages(t, ["fa", "en", "ru"])
    yield kb.single("label", "s:view:1:0:0")
    yield kb.url_button("label", "https://example.org")
    yield kb.back(t, "prev")
    yield kb.trial_panels_kb(t, [Row(id=1, name="main", location=locations[0]), Row(id=2, name="ب" * 65)])
    yield kb.locations_kb(t, locations)
    yield kb.guides_kb(t, [{"title": "آ" * 56}] * 16)
    yield kb.back_to_services(t)
    yield kb.move_kb(t, 2, locations)
    yield kb.confirm(t, "yes", "no")
    yield kb.departments_kb(t, locations)
    yield kb.copy_kb([("label", ""), ("🔥" * 70, "ل" * 300)])
    yield kb.copy_kb([])
    yield kb.extra_kb(t, 1, "gb", [1, 2, 3], 400, [(0, {"price": 9, "amount": 10})])
    yield kb.topup_methods_kb(t, 999, ["card", "bbc"])
    yield kb.amounts_kb(t, [100, 200, 300, 400])
    for prefs in ({"mode": "renew", "plan_id": 1}, {"mode": "extra", "gb": 4, "days": 9}, None, {}):
        yield kb.auto_renew_kb(t, 42, plans, gb_options=list(range(10)), day_options=[9], chosen=prefs)
    for a, b, c in product([True, False], repeat=3):
        yield kb.terms(t, reseller=a)
        yield kb.categories_kb(t, locations, 5, a, b, "back" if c else None, 6 if c else 0)
        yield kb.plans_kb(t, plans, back_cb="return", svc=5, kind="renew", custom=a)
        yield kb.durations_kb(t, [0, 10, 20], loc=1, cat=2, every=a, back_cb="return", custom=b)
        yield kb.checkout_kb(
            t, order_id=2, can_wallet=a, methods=["card", "bbc"], discount=b, bulk_plan=10 if c else 0
        )
        yield kb.wallet_kb(t, transfer=a)
        yield kb.history_kb(t, 42 if b else None)
        url = "https://example.org" if c else None
        yield kb.tickets_kb(
            t, [Row(id=4, subject="پیگیری", status=TicketStatus.CLOSED)], has_faq=a, intake=b, miniapp_url=url
        )
        yield kb.support_faq_kb(t, [{"q": "?" * 65}], miniapp_url=url)
        yield kb.ticket_kb(t, 5, a, can_reopen=b)
        yield layout.controls(t, layout.DEFAULTS, a)
        for auto in (True, False, None):
            prefs = dict(layout.DEFAULTS, columns=3 if b else 1, panel=int(c), prefix=int(a), volume=int(b))
            yield kb.services_kb(
                t,
                services,
                int(a),
                b,
                prefs=prefs,
                stock=c,
                muted=auto,
                all_links=a,
                claim=b,
                guides=c,
                claim_first=a,
            )
            for trial in (False, True):
                service = Row(id=3, is_trial=trial, panel=panel, volume_muted=c)
                yield kb.service_kb(
                    t,
                    service,
                    extras=(1 if a else None, 0 if b else None),
                    upgrade=b,
                    move=c,
                    card=a,
                    cancel=b,
                    link="x" * 300 if c else None,
                    auto=auto,
                )


def run(implementation):
    with ExitStack() as stack:
        for module in (cb, kb, layout):
            stack.enter_context(patch.object(module, "native", implementation))
        yield from callbacks()
        for cols, rows in product(range(-1, 11), range(-1, 24)):
            yield layout.page_shape(dict(columns=cols, rows=rows))
        for locale in ("fa", "en"):
            for markup in keyboards(Texts(locale)):
                yield markup.model_dump(exclude_none=True) if markup else None


if __name__ == "__main__":
    trace = Trace()
    reference = list(run(None))
    actual = list(run(trace))
    for i, (a, b) in enumerate(zip(reference, actual, strict=True)):
        assert a == b, (i, a, b)
    expected = {name for name in dir(_pauru) if name.startswith("kb_")}
    assert expected == trace.called, expected ^ trace.called
    assert len(trace.families) == 2 * len(classes)
    print(
        f"{len(actual)} comparisons passed for {len(classes)} callback families and {len(expected) - 2} keyboard operations"
    )
