"""Opt-in development bridge. A requested native build must actually be present."""

import os
from types import ModuleType

core: ModuleType | None = None
if os.getenv("PAURU_RUST_CORE") == "1":
    from paurubot import _pauru

    core = _pauru
