"""Telegram ticket rendering and short-lived private chat views."""

import html
import re


def transcript(lines: list[str], limit: int = 3900) -> str:
    # Drop whole earlier messages first, keeping markup and escaped entities intact.
    text = "\n\n".join(lines)
    if len(text) <= limit:
        return text
    kept = []
    used = 0
    for line in reversed(lines):
        if used + len(line) + 2 > limit:
            break
        kept.append(line)
        used += len(line) + 2
    if kept:
        return "…\n" + "\n\n".join(reversed(kept))
    plain = html.unescape(re.sub(r"<[^>]+>", "", lines[-1]))
    tail = []
    size = 1
    for char in reversed(plain):
        safe = html.escape(char, quote=False)
        if size + len(safe) > limit:
            break
        tail.append(safe)
        size += len(safe)
    return "…" + "".join(reversed(tail))
