from __future__ import annotations

import importlib

from fastapi import FastAPI

# Routers added phase by phase; each module exposes `router`.
OPTIONAL_ROUTERS: list[str] = [
    "pay",
    "webhooks",
    "card_sms",
    "telegram",
    "webapp",
    "tonpay_custom",
    "announcements",
    "webapp_staff",
    "webapp_own",
    "sub",
    "guest",
    "admin.dashboard",
    "admin.customers",
    "admin.commerce",
    "admin.catalog",
    "admin.manual_sales",
    "webapp_stock",
    "admin.panels",
    "admin.panel_capabilities",
    "admin.connection",
    "admin.domains",
    "tls_ask",
    "admin.growth",
    "admin.people",
    "admin.system",
    "admin.resale",
    "admin.accounts",
    "admin.own_bots",
    "admin.partner_bots",
    "admin.bot_links",
    "admin.tools",
    "admin.service_claims",
    "admin.cancellations",
    "admin.desk",
    "admin.search",
    "foxima",
]


def register_optional(app: FastAPI) -> None:
    for module_name in OPTIONAL_ROUTERS:
        module = importlib.import_module(f"paurubot.api.routes.{module_name}")
        app.include_router(module.router)
