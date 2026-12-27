//! Durations are signed microseconds. A zero limit is unlimited, not absent.
const MIB: i128 = 1 << 20;
const USAGE_FLOOR: i128 = 128 * MIB;
const HOUR: i128 = 3_600_000_000;

#[derive(Clone, Copy, Debug, Default)]
pub struct Target {
    pub set_expire: bool,
    pub expiry: Option<i64>,
    pub previous: Option<i64>,
    pub limit: Option<i128>,
    pub reset: bool,
    pub used_before: i128,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Observed {
    pub disabled: bool,
    pub limits_known: bool,
    pub expiry: Option<i64>,
    pub limit: i128,
    pub used: i128,
}

fn expiry_matches(t: &Target, actual: Option<i64>) -> bool {
    let Some(wanted) = t.expiry else {
        return actual.is_none();
    };
    let Some(actual) = actual else { return false };
    let slack = match t.previous {
        None => 300_000_000,
        Some(p) if p == wanted => 26 * HOUR,
        Some(p) => {
            // Python timedelta division rounds half microseconds to even.
            let diff = (i128::from(p) - i128::from(wanted)).abs();
            (diff / 2 + i128::from(diff % 4 == 3)).min(26 * HOUR)
        }
    };
    (i128::from(actual) - i128::from(wanted)).abs() <= slack
}

pub fn verify(t: Target, a: Observed) -> Vec<&'static str> {
    let mut issues = Vec::new();
    if a.disabled {
        issues.push("still_disabled");
    }
    if !a.limits_known {
        return issues;
    }
    if t.set_expire && !expiry_matches(&t, a.expiry) {
        issues.push("expire_mismatch");
    }
    if let Some(limit) = t.limit {
        let slack = if limit == 0 {
            0
        } else {
            (limit / 1000).max(16 * MIB)
        };
        if a.limit.abs_diff(limit) > slack as u128 {
            issues.push("limit_mismatch");
        }
    }
    if t.reset && t.used_before >= USAGE_FLOOR && a.used >= t.used_before {
        issues.push("usage_not_reset");
    }
    issues
}

pub fn reset_confirmed(reset: bool, known: bool, before: i128, used: i128) -> bool {
    reset && known && before >= USAGE_FLOOR && (0..before).contains(&used)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blind_panels_cannot_prove_reset() {
        assert!(!reset_confirmed(true, false, USAGE_FLOOR, 0));
        assert!(!reset_confirmed(true, true, USAGE_FLOOR - 1, 0));
        assert!(reset_confirmed(true, true, USAGE_FLOOR, 0));
        let t = Target {
            set_expire: true,
            expiry: Some(1),
            limit: Some(1 << 30),
            ..Default::default()
        };
        assert_eq!(
            verify(
                t,
                Observed {
                    disabled: true,
                    ..Default::default()
                }
            ),
            ["still_disabled"]
        );
    }
    #[test]
    fn exact_thresholds() {
        const HOUR: i64 = 3_600_000_000;
        let t = Target {
            set_expire: true,
            expiry: Some(5 * HOUR),
            previous: Some(3 * HOUR),
            limit: Some(0),
            reset: true,
            used_before: USAGE_FLOOR,
        };
        let mut a = Observed {
            limits_known: true,
            expiry: Some(4 * HOUR),
            ..Default::default()
        };
        assert!(verify(t, a).is_empty());
        a.expiry = Some(4 * HOUR - 1);
        a.limit = 1;
        a.used = USAGE_FLOOR;
        assert_eq!(
            verify(t, a),
            ["expire_mismatch", "limit_mismatch", "usage_not_reset"]
        );
    }
}
