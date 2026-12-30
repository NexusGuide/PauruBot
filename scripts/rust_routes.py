"""List FastAPI operations still missing from the dev Rust router.

This checks registration only. It includes opt-in routes and does not
assert that authentication, response bodies or side effects are equivalent.
"""

import argparse
import re
from collections import Counter
from pathlib import Path

from paurubot.api.app import create_app

ROOT = Path(__file__).resolve().parents[1]
ROUTE = re.compile(r'\.route\(\s*"(/api/[^"]+)",\s*(?:axum::routing::)?(\w+)\(')
METHODS = {"get", "put", "patch", "post", "delete", "options", "head"}


def normalize(path: str) -> str:
    return re.sub(r"{[^}]+}", "{}", path)


def registrations(source: str) -> set[tuple[str, str]]:
    routes = set()
    for match in ROUTE.finditer(source):
        path, method = match.groups()
        routes.add((method, normalize(path)))
        # Axum can merge multiple method routers under the same .route().
        # Stop at the closing parenthesis so a later router cannot leak in.
        depth = 2
        for token in re.finditer(
            r'"(?:\\.|[^"\\])*"|[()]|\.merge\(\s*(\w+)\(|\.(\w+)\(', source[match.end() :]
        ):
            if token.group(1):
                depth += 2
                if token.group(1) in METHODS:
                    routes.add((token.group(1), normalize(path)))
            elif token.group(2):
                # Chained Axum verbs belong to the outer MethodRouter, not
                # arbitrary method calls nested inside handler configuration.
                if depth == 1 and token.group(2) in METHODS:
                    routes.add((token.group(2), normalize(path)))
                depth += 1
            elif token[0] == "(":
                depth += 1
            elif token[0] == ")":
                depth -= 1
                if not depth:
                    break
    return routes


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--list", action="store_true", help="show missing operations")
    args = parser.parse_args()
    paths = create_app().openapi()["paths"]
    api = {
        (method, normalize(path)): path
        for path, operations in paths.items()
        if path.startswith("/api/")
        for method in operations
        if method in METHODS
    }
    native = {
        operation
        for source in (ROOT / "rust/server/src").rglob("*.rs")
        for operation in registrations(source.read_text(encoding="utf-8"))
    }
    missing = api.keys() - native
    print(f"Matched {len(api.keys() & native)} of {len(api)} documented /api/ operations")
    for group, count in sorted(Counter(p.split("/")[2] for _, p in missing).items()):
        print(f"{group}: {count} missing")
    if args.list:
        for method, path in sorted(missing, key=lambda pair: pair[::-1]):
            print(method.upper(), api[method, path])
    if extra := native - api.keys():
        raise SystemExit(f"Unmatched Rust registrations: {sorted(extra)}")


if __name__ == "__main__":
    main()
