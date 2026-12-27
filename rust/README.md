# PauruBot Rust migration on dev

The compatibility baseline is stable v0.6.3. The Rust domain crate has no Python, database, network or Telegram dependencies. The PyO3 extension is a temporary adapter for existing callers. PostgreSQL migrations, authentication, payment settlement, service writes, panel verification, queue leases, Telegram delivery and the web app still use their existing implementations.

## Run on Linux

Use Rust 1.90 and the project's Python environment (CPython 3.12 or later). From the repository root, with the default Cargo target directory, run

```sh
cargo fmt --manifest-path rust/Cargo.toml --all --check
cargo test --locked --manifest-path rust/Cargo.toml -p pauru-core
cargo clippy --locked --manifest-path rust/Cargo.toml --workspace --all-targets -- -D warnings
PYO3_NO_PYTHON=1 cargo build --manifest-path rust/Cargo.toml --locked --release
cp rust/target/release/lib_pauru.so paurubot/_pauru.so
PYTHONPATH=. python scripts/rust_parity.py
```

The dev Docker build compiles the extension and runs the same offline comparison. The Python path is the default. Set `PAURU_RUST_CORE=1` only in the development service environment and recreate the affected containers to activate it. Remove the setting and recreate to return to Python. Requesting Rust without its extension fails at startup. No additional database or tokens are needed by the native code.

## Scope of this step

- Alerts use integer traffic thresholds, time thresholds and shop-local quiet hours. Python retains calendar and time zone conversion.
- Quotes use integer rounding to hundreds with half-even ties, fixed and percentage codes and discount caps. Price calculations beyond the compatibility range use the original Python rules. Customer eligibility, code validity, redemption and reseller floors stay with the existing application.
- Renewals handle policy selection, carried and unlimited volume, usage reset and legal state transitions. Python retains expiry arithmetic, stored snapshots, retry records and writes.

The comparison script checks both implementations with the same inputs and all renewal state pairs. Run the existing service, pricing and renewal suites twice against a disposable test database with the flag set to 0 and 1. Test fixtures reset the database schema and Redis. Never point them at a live instance.

Next, port the remaining renewal target and verification rules, followed by persistence and worker transactions. Keep side effects single-writer and compare read-only results before moving traffic. Do not use the size of the extension as a measure of the memory or performance of the complete bot.
