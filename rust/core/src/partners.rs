//! Integer partner pricing in tomans. Widen before multiplying database values.
pub type Axis = (i64, i64, bool, i64);
pub fn floor(gb: Axis, days: Axis) -> Result<i128, &'static str> {
    if gb.0 < 0 || days.0 < 0 {
        return Err("invalid_plan_limits");
    }
    let cost = |(qty, rate, unlimited, flat): Axis, error| {
        if qty > 0 {
            Ok(i128::from(qty) * i128::from(rate.max(0)))
        } else if unlimited {
            Ok(i128::from(flat.max(0)))
        } else {
            Err(error)
        }
    };
    Ok(cost(gb, "partner_unlimited_gb_forbidden")?
        + cost(days, "partner_unlimited_days_forbidden")?)
}
pub fn starter(floor: i64, parent: i64, markup: i64) -> i128 {
    let target = if floor <= 0 {
        i128::from(parent.max(0))
    } else {
        i128::from(floor) * i128::from(100 + markup.clamp(0, 500)) / 100
    };
    (target + 999) / 1000 * 1000
}
pub fn percent(
    base: i64,
    kind: &str,
    sales: i64,
    tiers: &[(i64, i64)],
    renewal: Option<i64>,
) -> i64 {
    if kind.to_ascii_lowercase().contains("renew")
        && let Some(p) = renewal
    {
        return p.clamp(0, 100);
    }
    tiers
        .iter()
        .filter(|(threshold, _)| sales >= *threshold)
        .max_by_key(|(threshold, _)| *threshold)
        .map_or(base, |(_, p)| *p)
        .clamp(0, 100)
}
pub fn share(sale: i64, cost: i64, mode: &str, pct: i64) -> i128 {
    let amount = i128::from(sale.max(0));
    if mode == "markup" {
        (amount - i128::from(cost.max(0))).max(0)
    } else {
        amount * i128::from(pct.clamp(0, 100)) / 100
    }
}
pub fn trial(
    allowed: bool,
    enabled: bool,
    request: (i64, i64, i64),
    limits: (i64, i64, i64),
) -> (bool, i64, i64, i64) {
    if !allowed {
        return (false, 0, 0, 0);
    }
    (
        enabled,
        request.0.clamp(1, limits.0.max(1)),
        request.1.clamp(1, limits.1.max(1)),
        request.2.clamp(0, limits.2.max(0)),
    )
}
pub fn pause(trials: i64, paid: i64, min: i64, max: i64) -> bool {
    min > 0
        && max > 0
        && trials >= min
        && i128::from(trials) > i128::from(paid.max(1)) * i128::from(max)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wide_prices() {
        let x = i64::MAX;
        assert_eq!(
            floor((x, x, false, 0), (x, x, false, 0)),
            Ok(2 * i128::from(x) * i128::from(x))
        );
        assert_eq!(share(x, 0, "percent", 100), i128::from(x));
        assert!(!pause(x, x, 1, x));
    }
    #[test]
    fn precedence() {
        assert_eq!(
            percent(10, "purchase", 200, &[(0, 20), (200, 30), (200, 40)], None),
            40
        );
        assert_eq!(percent(10, "renew", 200, &[(0, 20)], Some(0)), 0);
        assert_eq!(starter(1001, 9000, 0), 2000);
    }
}
