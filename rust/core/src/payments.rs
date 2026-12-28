//! Integer checkout calculations and payment review policy. No side effects.
pub fn due(amount: i64, balance: i64) -> i128 {
    let difference = i128::from(amount) - i128::from(balance);
    (difference.max(0) + 999) / 1000 * 1000
}
pub fn stars(amount: i64, rate: i64) -> i64 {
    1 + (amount.max(1) - 1) / rate.max(1)
}
pub type Tier = (String, i64, i64, Option<i64>);
pub fn bonus(provider: &str, amount: i64, rules: &[Tier]) -> i128 {
    rules
        .iter()
        .filter(|(name, min, _, _)| (name == "*" || name == provider) && amount >= *min)
        .map(|(_, _, percent, cap)| {
            let value = (i128::from(amount) * i128::from(*percent)).div_euclid(100);
            cap.filter(|v| *v != 0)
                .map_or(value, |n| value.min(i128::from(n)))
        })
        .fold(0, i128::max)
}
#[derive(Debug, PartialEq)]
pub struct Review {
    pub credit: Option<i64>,
    pub manual: bool,
    pub awaiting: bool,
    pub voidable: bool,
}
pub fn review(
    status: &str,
    provider: &str,
    late: bool,
    disputed_amount: Option<i64>,
    mismatch: bool,
    fulfilled: bool,
) -> Review {
    let credit = disputed_amount.filter(|v| status == "disputed" && *v > 0);
    let manual = provider == "card" || late || credit.is_some();
    Review {
        credit,
        manual,
        awaiting: credit.is_some()
            || (status == "disputed" && mismatch)
            || (status == "verifying" && manual),
        voidable: status == "paid" && fulfilled && manual,
    }
}
#[test]
fn money_boundaries() {
    assert_eq!(due(i64::MAX, i64::MIN), 18_446_744_073_709_552_000);
    assert_eq!(due(1, 1), 0);
    assert_eq!(stars(i64::MAX, 1), i64::MAX);
    assert_eq!(stars(9_007_199_254_740_993, 2), 4_503_599_627_370_497);
    assert_eq!(
        bonus(
            "card",
            105,
            &[("*".into(), 0, 50, Some(3)), ("card".into(), 100, 10, None)]
        ),
        10
    );
}
#[test]
fn disputed_amount_is_not_always_manual() {
    let rial = review("disputed", "rial", false, None, true, false);
    assert!(rial.awaiting && !rial.manual && !rial.voidable);
    let paid = review("paid", "stars", false, Some(80), false, true);
    assert!(!paid.voidable && paid.credit.is_none());
}
