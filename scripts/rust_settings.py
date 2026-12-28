"""Generate and verify the Rust settings catalog and compare native rules offline."""

import json
import sys
from pathlib import Path
from unittest.mock import patch

from paurubot.api.routes.foxima import FOXIMA_SETTING_KEYS
from paurubot.bot import button_looks, menu
from paurubot.core import settings as s
from paurubot.foxima import ux
from paurubot.payments.engine import PROVIDERS


def catalog():
    return {
        "specs": [
            dict(key=k, kind=v.kind.__name__, group=v.group, default=v.default, secret=v.secret)
            for k, v in s.SPECS.items()
        ],
        "alerts": sorted(s.ALERT_KEYS),
        "sections": list(s.DAILY_SECTIONS),
        "providers": sorted(PROVIDERS),
        "foxima": list(FOXIMA_SETTING_KEYS),
        "labels": list(button_looks.label_keys()),
        "buttons": list(menu.BUTTONS),
        "menu": menu.DEFAULT_LAYOUT,
        "layout": ux.default_account_layout(),
        "metadata": dict(
            media_sections=list(ux.MEDIA_SECTIONS),
            trust_events=list(ux.TRUST_EVENTS),
            account_buttons=ux.ACCOUNT_BUTTON_REGISTRY,
            service_keyboard_screens=ux.SERVICE_KEYBOARD_SCREENS,
        ),
    }


def compare():
    from paurubot import _pauru

    samples = [None, False, True, 0, 1, -1, 2, 1.9, " yes ", "off", "NULL", "", "۹", "invalid", [], {}]
    probes = {
        "start_effect": ["👍", "😍"],
        "start_reaction": ["😍", "❤️"],
        "trial_panel_ids": [[1, 2], [False], [-1]],
        "service_import_paths": ["/abc/a/, /a~", "/", "/..", "a", "/a//b"],
        "service_import_owners": ["foo@bar, second", "a/b"],
        "connection_guides": [[dict(title="راهنما", text="سلام", link="https://a")]],
        "auto_replies": [[dict(words=["سلام"], text="سلام")], [dict(words=[], text="a")]],
        "support_faq": [[dict(q="a", a="b")], [dict(q="a", a="b", btn_text="orphan")]],
        "extra_packages": [[dict(unit="gb", amount=1, price=0)]],
        "bulk_buy_tiers": [[dict(min=2, percent=90)]],
        "payment_method_rules": [[dict(provider=next(iter(PROVIDERS)), min=1, max=i)] for i in [0, 1, 2]],
        "wallet_topup_presets": [[1] * 8, [1] * 9, [True]],
        "cron_overrides": [
            {"worker.heartbeat": {"enabled": False}},
            {"a": {"interval_seconds": 29}},
            {"a": {"interval_seconds": 30}},
        ],
    }

    def run(key, value):
        try:
            val = s.coerce(key, value)
            s._check(key, val)
            return type(val), val
        except ValueError as e:
            return type(e), str(e)

    cases = []
    for k, spec in s.SPECS.items():
        values = samples + [spec.default] + probes.get(k, [])
        if spec.kind is int:
            values += [
                x + d
                for x in (
                    7,
                    10,
                    20,
                    23,
                    30,
                    50,
                    72,
                    90,
                    100,
                    168,
                    365,
                    720,
                    1000,
                    1440,
                    3500,
                    3600,
                    3650,
                    8760,
                    10000,
                    10080,
                    36500,
                    100000,
                    102400,
                    1000000,
                    10**9,
                    2 * 10**9,
                    2147483647,
                    10**11,
                )
                for d in (-1, 0, 1)
            ]
        if spec.kind is list and k not in ("button_looks", "miniapp_themes"):
            values += [[1], [False], [""], ["a"], [None]]
        cases.extend((k, v) for v in values)
    with patch.object(s, "native", None):
        expected = [run(k, v) for k, v in cases]
    with patch.object(s, "native", _pauru):
        for (k, v), want in zip(cases, expected, strict=True):
            actual = run(k, v)
            assert actual == want, (k, v, want, actual)
    print(f"{len(cases)} settings comparisons across {len(s.SPECS)} keys")


if __name__ == "__main__":
    path = Path(__file__).resolve().parents[1] / "rust/core/src/settings.json"
    content = json.dumps(catalog(), ensure_ascii=False, indent=2) + "\n"
    if "--write" in sys.argv:
        path.write_text(content)
    else:
        assert path.read_text() == content, "Regenerate with python scripts/rust_settings.py --write"
        compare()
