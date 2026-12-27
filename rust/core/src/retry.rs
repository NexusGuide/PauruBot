//! A missing delay means the job is terminal. Jitter is injected for deterministic tests.
pub fn delay(
    attempt: i32,
    maximum: i32,
    retry: bool,
    config: bool,
    after: f64,
    backoff: f64,
) -> Option<f64> {
    if !retry || attempt >= maximum {
        return None;
    }
    let exponent = attempt.saturating_sub(1).clamp(0, 8);
    let delay = if config {
        (60.0 * 2f64.powi(exponent)).min(3600.0)
    } else {
        backoff
    };
    Some(delay.max(after))
}
pub fn backoff(attempt: i32, jitter: f64) -> f64 {
    (15.0 * 2f64.powi(attempt.saturating_sub(1).clamp(0, 8))).min(3600.0) * jitter
}
#[test]
fn capped() {
    assert_eq!(delay(8, 8, true, false, 0., 1.), None);
    assert_eq!(delay(1, 8, false, true, 0., 1.), None);
    assert_eq!(delay(1, 8, true, true, 0., 0.8), Some(60.));
    assert_eq!(delay(7, 8, true, true, 3800., 1.), Some(3800.));
    assert_eq!(backoff(5000, 0.8), 2880.);
}
