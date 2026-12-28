"""Generate the dev Rust input allowlists from the partner API contracts."""

import json
import sys
from pathlib import Path

from paurubot.api.routes.admin import partner_bots as api
from paurubot.core.partner_bots import GATEWAY_CREDENTIALS


def schema(model):
    out = {}
    props = model.model_json_schema()["properties"]
    for k, f in model.model_fields.items():
        prop = props[k]
        info = prop.get("anyOf", [prop])[0]
        rule = {
            name: value
            for name, value in info.items()
            if name in {"minimum", "maximum", "maxLength", "minLength", "enum", "type"}
        }
        if not f.is_required():
            rule["default"] = f.get_default(call_default_factory=True)
        out[k] = rule
    return out


def compare():
    from itertools import product
    from types import SimpleNamespace
    from unittest.mock import patch

    from paurubot import _pauru
    from paurubot.core import partner_bots as pb
    from paurubot.core import partner_network as pn

    def cases():
        amounts = (-1, 0, 1, 999, 1000, 2500, 2**63 - 1, 2**80)
        for a, b, pct in product(amounts, amounts, (-1, 0, 1, 20, 99, 100, 500, 700)):
            for mode in ("markup", "percent"):
                yield pb.calculate_partner_share(
                    sale_amount=a, floor_cost=b, mode=mode, commission_percent=pct
                )
            yield pn.compute_starter_price(a, b, pct)
            yield pn.evaluate_trial_ratio(
                trials_count=a, paid_orders_count=b, min_trials=10, max_trials_per_sale=pct
            )
        for g, d, allow_g, allow_d in product(amounts, amounts, (True, False), (True, False)):
            cfg = SimpleNamespace(
                min_price_per_gb=1000,
                min_price_per_day=500,
                allow_unlimited_gb=allow_g,
                allow_unlimited_days=allow_d,
                min_unlimited_gb_price=70000,
                min_unlimited_days_price=50000,
                trial_max_gb=5,
                trial_max_days=2,
                trial_max_daily=15,
                allow_trials=allow_g,
            )
            try:
                yield pb.calculate_floor_price(cfg, None, data_gb=g, days=d)
            except pb.PartnerBotError as exc:
                yield exc.key
            yield pb.clamp_partner_trial(cfg, enabled=allow_d, gb=g, days=d, daily_quota=d)
        for sales, renewal, kind in product(amounts, (None, 0, 80, 150), ("renew", "purchase", "auto_renew")):
            policy = SimpleNamespace(
                commission_percent=10,
                renewal_commission_percent=renewal,
                commission_tiers=[
                    dict(min_sales=1000, percent=20),
                    dict(min_sales=2500, percent=40),
                    dict(min_sales=2500, percent=60),
                ],
            )
            yield pb.resolve_commission_percent(policy, order_kind=kind, monthly_gross_sales=sales)

    with patch.object(pb, "native", None), patch.object(pn, "native", None):
        expected = list(cases())
    with patch.object(pb, "native", _pauru), patch.object(pn, "native", _pauru):
        for i, (a, b) in enumerate(zip(expected, cases(), strict=True)):
            assert a == b, (i, a, b)
    print(f"{len(expected)} partner pricing, commission and trial comparisons passed")


if __name__ == "__main__":
    path = Path(__file__).resolve().parents[1] / "rust/server/src/management/partner_schema.json"
    data = dict(
        preset=schema(api.PresetBody),
        config=schema(api.UpdatePartnerBotBody),
        binding=schema(api.UpdateBindingBody),
        gateways=GATEWAY_CREDENTIALS,
    )
    generated = json.dumps(data, sort_keys=True, indent=2) + "\n"
    if "--write" in sys.argv:
        path.write_text(generated)
    else:
        assert path.read_text() == generated, "Run python scripts/rust_partners.py --write"
        compare()
