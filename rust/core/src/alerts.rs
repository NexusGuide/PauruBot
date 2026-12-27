const GIB: i128 = 1 << 30;

pub fn low_volume(limit: i64, used: i64, percent: i64, gib: i64) -> bool {
    if limit <= 0 {
        return false;
    }
    let remaining = (i128::from(limit) - i128::from(used)).max(0);
    (percent > 0 && remaining * 100 <= i128::from(percent) * i128::from(limit))
        || (gib > 0 && remaining <= i128::from(gib) * GIB)
}

pub fn expiring(seconds: f64, days: i64, total: Option<f64>, percent: i64) -> bool {
    seconds > 0.0
        && ((days > 0 && seconds <= days as f64 * 86400.0)
            || (percent > 0
                && total.is_some_and(|t| t > 0.0 && seconds * 100.0 <= percent as f64 * t)))
}

/// Return the local end hour and whether it falls on the following day.
/// Calendar and time zone arithmetic stay with the caller.
pub fn quiet_release(hour: u8, start: i64, end: i64) -> Option<(u8, bool)> {
    let start = start.rem_euclid(24) as u8;
    let end = end.rem_euclid(24) as u8;
    let inside = if start <= end {
        (start..end).contains(&hour)
    } else {
        hour >= start || hour < end
    };
    inside.then_some((end, hour >= end))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits_and_overage() {
        assert!(!low_volume(0, 100, 10, 1));
        assert!(low_volume(i64::MAX, i64::MAX, 1, 0));
        assert!(!low_volume(i64::MAX, 0, 99, 0));
        assert!(low_volume(2 << 30, 1 << 30, 0, 1));
        assert!(low_volume(100, 90, 10, 0));
        assert!(!low_volume(100, 89, 10, 0));
    }
    #[test]
    fn time_boundaries() {
        assert!(!expiring(0., 3, None, 0));
        assert!(expiring(50., 0, Some(500.), 10));
        assert_eq!(quiet_release(23, 22, 7), Some((7, true)));
        assert_eq!(quiet_release(6, -2, 7), Some((7, false)));
        assert_eq!(quiet_release(7, 22, 7), None);
        assert_eq!(quiet_release(12, 12, 12), None);
    }
}
