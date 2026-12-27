#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    Append,
    Reset,
    Keep,
}

impl Rule {
    pub fn label(self) -> &'static str {
        match self {
            Self::Append => "append",
            Self::Reset => "reset",
            Self::Keep => "keep",
        }
    }
}

use Rule::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy(pub Rule, pub Rule, pub bool);

pub fn policy(kind: &str, mode: &str, queued: bool, lapsed: bool, carry: bool) -> Option<Policy> {
    let fresh = Policy(Reset, Reset, true);
    let extend = Policy(Append, Reset, true);
    Some(match kind {
        "upgrade" => fresh,
        "extra_volume" => Policy(Keep, Append, false),
        "extra_days" => Policy(Append, Keep, false),
        "renew" if lapsed => fresh,
        "renew" => match mode {
            "restart_reset" => fresh,
            "extend_carry" | "restart_carry" if queued && !carry => extend,
            "extend_carry" => Policy(Append, Append, false),
            "restart_carry" => Policy(Reset, Append, true),
            _ => extend,
        },
        _ => return None,
    })
}

/// None leaves the panel limit alone. Zero explicitly sets unlimited volume.
pub fn volume(
    rule: Rule,
    reset: bool,
    limit: i64,
    used: i64,
    purchased: i64,
    addon: bool,
) -> (Option<i128>, bool) {
    if rule == Keep {
        return (None, reset);
    }
    if !addon && purchased <= 0 {
        return (Some(0), rule == Reset);
    }
    if addon && limit == 0 {
        return (Some(0), false);
    }
    let remaining = if rule == Reset || limit == 0 {
        0
    } else {
        (i128::from(limit) - i128::from(used)).max(0)
    };
    (
        Some(remaining + i128::from(purchased) + if reset { 0 } else { i128::from(used) }),
        reset,
    )
}

pub fn allowed(current: Option<&str>, wanted: &str) -> bool {
    matches!(
        (current, wanted),
        (None, "pending")
            | (Some("pending"), "running" | "failed")
            | (Some("running"), "applied" | "uncertain")
            | (Some("uncertain"), "running" | "reconciled" | "failed")
    )
}

/// Compute the target as an offset from now. None with set=true clears expiry.
pub fn expiry(rule: Rule, remaining: Option<i64>, days: i64, addon: bool) -> (bool, Option<i128>) {
    if rule == Rule::Keep || (addon && remaining.is_none()) {
        return (false, None);
    }
    if days <= 0 {
        return (true, None);
    }
    let carry = if rule == Rule::Append {
        remaining.unwrap_or_default().max(0)
    } else {
        0
    };
    (
        true,
        Some(i128::from(carry) + i128::from(days) * 86_400_000_000),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserve_and_reset() {
        assert_eq!(
            volume(Append, false, 100, 40, 20, false),
            (Some(120), false)
        );
        assert_eq!(volume(Append, true, 100, 40, 20, false), (Some(80), true));
        assert_eq!(volume(Append, false, 0, 40, 20, true), (Some(0), false));
        assert_eq!(volume(Keep, false, 100, 40, 20, true), (None, false));
        assert_eq!(
            policy("renew", "restart_carry", true, false, false),
            Some(Policy(Append, Reset, true))
        );
        assert_eq!(
            policy("renew", "restart_carry", true, false, true),
            Some(Policy(Reset, Append, true))
        );
        assert_eq!(
            policy("purchase", "extend_reset", false, false, false),
            None
        );
    }
    #[test]
    fn cannot_repeat_or_refund_applied_change() {
        assert!(!allowed(Some("applied"), "running"));
        assert!(!allowed(Some("applied"), "failed"));
        assert!(allowed(Some("uncertain"), "reconciled"));
    }
}
