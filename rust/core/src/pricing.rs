//! Whole Toman. Preserve the existing nearest-hundred, ties-to-even rule.
#[derive(Debug, Clone, Copy)]
pub enum Discount {
    Fixed(i64),
    Percent(i64),
}

pub fn after_percent(price: i64, percent: i64) -> i128 {
    let product = i128::from(price) * (100 - i128::from(percent.clamp(0, 100)));
    let hundreds = product.div_euclid(10_000);
    let rest = product.rem_euclid(10_000);
    let up = rest > 5_000 || (rest == 5_000 && hundreds % 2 != 0);
    (hundreds + i128::from(up)) * 100
}

pub fn code_discount(amount: i64, code: Discount, cap: Option<i64>) -> i64 {
    if amount <= 0 {
        return 0;
    }
    let raw = match code {
        Discount::Fixed(n) => i128::from(n),
        Discount::Percent(p) => i128::from(amount) - after_percent(amount, p),
    };
    let ceiling = cap.filter(|&c| c != 0).unwrap_or(amount).clamp(0, amount);
    raw.clamp(0, i128::from(ceiling)) as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ties_and_caps() {
        assert_eq!(after_percent(500, 50), 200);
        assert_eq!(after_percent(700, 50), 400);
        assert_eq!(code_discount(500, Discount::Percent(50), Some(10)), 10);
        assert_eq!(code_discount(500, Discount::Fixed(999), Some(0)), 500);
        assert_eq!(code_discount(500, Discount::Fixed(-1), None), 0);
        assert_eq!(
            code_discount(i64::MAX, Discount::Percent(100), None),
            i64::MAX
        );
    }
}
