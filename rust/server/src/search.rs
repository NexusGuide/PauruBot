pub(super) fn number(q: &str) -> Option<i64> {
    if q.is_empty() {
        return None;
    }
    q.chars().try_fold(0i64, |acc, c| {
        let digit = match c {
            '۰'..='۹' => c as u32 - '۰' as u32,
            '٠'..='٩' => c as u32 - '٠' as u32,
            _ => c.to_digit(10)?,
        };
        acc.checked_mul(10)?.checked_add(i64::from(digit))
    })
}
/// Parameter for ILIKE ... ESCAPE '!'. User input is always literal.
pub(super) fn contains(q: &str) -> Option<String> {
    (!q.is_empty()).then(|| {
        format!(
            "%{}%",
            q.replace('!', "!!").replace('%', "!%").replace('_', "!_")
        )
    })
}
#[test]
fn literal_search() {
    assert_eq!(contains(""), None);
    assert_eq!(contains("!%_").as_deref(), Some("%!!!%!_%"));
}
#[test]
fn numeric_search() {
    assert_eq!(number("۲٣4"), Some(234));
    assert_eq!(number(""), None);
    assert_eq!(number(&"9".repeat(64)), None);
}
