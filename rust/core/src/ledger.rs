//! Integer, double-entry posting rules. Keep first occurrence order for error reporting.
use std::collections::BTreeMap;
pub type Line = (i64, i64);
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Empty,
    Unbalanced,
    Overflow,
    Unknown,
    CrossShop,
    Insufficient(i64, i64, i128),
}
impl Error {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Empty => "journal has no effect",
            Self::Unbalanced => "journal does not balance",
            Self::Overflow => "ledger amount out of range",
            Self::Unknown => "unknown ledger account",
            Self::CrossShop => "cross-shop posting is not allowed",
            Self::Insufficient(..) => "insufficient funds",
        }
    }
}
pub fn merge(lines: &[Line]) -> Result<Vec<Line>, Error> {
    let mut sums = BTreeMap::new();
    let mut order = Vec::new();
    for &(id, n) in lines {
        let total = sums.entry(id).or_insert_with(|| {
            order.push(id);
            0i128
        });
        *total += i128::from(n);
    }
    if sums.values().all(|&v| v == 0) {
        return Err(Error::Empty);
    }
    if sums.values().sum::<i128>() != 0 {
        return Err(Error::Unbalanced);
    }
    order
        .into_iter()
        .filter(|id| sums[id] != 0)
        .map(|id| Ok((id, i64::try_from(sums[&id]).map_err(|_| Error::Overflow)?)))
        .collect()
}
/// (id, shop, balance, allow_negative) from rows locked in ascending ID order.
pub type Account = (i64, i64, i64, bool);
pub fn project(shop: i64, merged: &[Line], accounts: &[Account]) -> Result<Vec<Line>, Error> {
    let rows: BTreeMap<_, _> = accounts
        .iter()
        .map(|&(id, s, b, a)| (id, (s, b, a)))
        .collect();
    if rows.len() != merged.len() {
        return Err(Error::Unknown);
    }
    merged
        .iter()
        .map(|&(id, delta)| {
            let &(owner, balance, negative) = rows.get(&id).ok_or(Error::Unknown)?;
            if owner != shop {
                return Err(Error::CrossShop);
            }
            let next = i128::from(balance) + i128::from(delta);
            if next < 0 && !negative {
                return Err(Error::Insufficient(id, balance, -i128::from(delta)));
            }
            Ok((id, i64::try_from(next).map_err(|_| Error::Overflow)?))
        })
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_and_order() {
        assert_eq!(
            merge(&[(9, 10), (2, -15), (9, 5), (7, 0)]),
            Ok(vec![(9, 15), (2, -15)])
        );
        assert_eq!(merge(&[(9, 1), (9, -1)]), Err(Error::Empty));
        assert_eq!(merge(&[(1, 2)]), Err(Error::Unbalanced));
        assert_eq!(
            merge(&[(1, i64::MAX), (1, 1), (2, i64::MIN)]),
            Err(Error::Overflow)
        );
    }
    #[test]
    fn limits() {
        let lines = [(2, -10), (1, 10)];
        let rows = [(1, 3, 0, true), (2, 3, 9, false)];
        assert_eq!(
            project(3, &lines, &rows),
            Err(Error::Insufficient(2, 9, 10))
        );
        assert_eq!(project(4, &lines, &rows), Err(Error::CrossShop));
        assert_eq!(project(3, &lines, &rows[..1]), Err(Error::Unknown));
        assert_eq!(
            project(3, &lines, &[(1, 3, i64::MAX, true), (2, 3, 10, false)]),
            Err(Error::Overflow)
        );
    }
}
