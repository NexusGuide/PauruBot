#!/usr/bin/env bash
# Run at repository root with the project's Python dependencies and local test services.
set -euo pipefail
export PYTHONPATH="$PWD${PYTHONPATH:+:$PYTHONPATH}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/rust/target}"
export PYO3_NO_PYTHON=1
export PAURU_TEST_DATABASE_URL="${DATABASE_URL:?set a local test database URL}"
: "${REDIS_URL:?set a local Redis URL}"
(
  cd rust
  cargo fmt --all --check
  cargo test --workspace --locked
  cargo test --locked -p pauru-server --test postgres -- --ignored
  cargo test --locked -p pauru-server --bin pauru-server maintenance::tests::retention_and_replay -- --ignored --exact
  PAURU_TEST_REDIS_URL="$REDIS_URL" cargo test --locked -p pauru-server --test standalone -- --ignored
  cargo clippy --workspace --all-targets --locked -- -D warnings
  cargo build --locked -p pauru-server -p pauru-python
)
cp "$CARGO_TARGET_DIR/debug/lib_pauru.so" paurubot/_pauru.so.new
mv paurubot/_pauru.so.new paurubot/_pauru.so
python scripts/rust_migrations.py --check
python scripts/rust_migration_smoke.py "$CARGO_TARGET_DIR/debug/pauru-server"
python scripts/rust_parity.py
python scripts/rust_settings.py
python scripts/rust_messages.py
python scripts/rust_partners.py
python scripts/rust_operations.py
python scripts/rust_fulfillment.py
python scripts/rust_keyboards.py
python scripts/rust_server_smoke.py "$CARGO_TARGET_DIR/debug/pauru-server"
python scripts/rust_management_smoke.py "$CARGO_TARGET_DIR/debug/pauru-server"
python scripts/rust_webapp_smoke.py "$CARGO_TARGET_DIR/debug/pauru-server"
