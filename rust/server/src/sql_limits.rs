//! Per-process pool budget and per-connection PostgreSQL deadlines.
use std::env;

#[derive(Clone, Copy, Debug)]
pub(super) struct Limits {
    pub connections: u32,
    pub acquire_ms: u32,
    pub statement_ms: u32,
}

fn bounded(
    name: &str,
    value: Result<String, env::VarError>,
    default: u32,
    max: u32,
) -> Result<u32, String> {
    match value {
        Err(env::VarError::NotPresent) => Ok(default),
        other => other
            .ok()
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|n| (1..=max).contains(n))
            .ok_or_else(|| format!("{name} must be an integer in 1..={max}")),
    }
}

impl Limits {
    pub fn load(reconcile: bool) -> Result<Self, String> {
        let read = |key: &str, default, max| bounded(key, env::var(key), default, max);
        Ok(Self {
            connections: read("PAURU_RUST_DB_CONNECTIONS", 5, 64)?,
            acquire_ms: read("PAURU_RUST_DB_ACQUIRE_MS", 2000, 30000)?,
            statement_ms: if reconcile {
                read("PAURU_RUST_RECONCILE_MS", 120000, 600000)?
            } else {
                read("PAURU_RUST_STATEMENT_MS", 2500, 60000)?
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deadlines_cannot_be_disabled_or_overflow() {
        assert_eq!(
            bounded("test", Err(env::VarError::NotPresent), 2500, 60000),
            Ok(2500)
        );
        for v in ["0", "-1", "", "2s", "60001", "4294967296"] {
            assert!(bounded("test", Ok(v.into()), 2500, 60000).is_err());
        }
        for v in [1, 3500, 60000] {
            assert_eq!(bounded("test", Ok(v.to_string()), 2500, 60000), Ok(v));
        }
    }
}
