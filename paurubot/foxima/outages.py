"""Canonical Persian names for reports. Keep callback indices stable across locales."""

from paurubot.i18n import catalog

PROVINCES = [catalog("fa")[f"outage_region_{i}"] for i in range(31)]
OPERATORS = [catalog("fa")[f"outage_network_{i}"] for i in range(10)]
