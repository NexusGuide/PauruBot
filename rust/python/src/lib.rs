use pauru_core::{alerts, pricing, renewal};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

#[pyfunction]
fn low_volume(limit: i64, used: i64, percent: i64, gib: i64) -> bool {
    alerts::low_volume(limit, used, percent, gib)
}

#[pyfunction(signature=(seconds,days,total,percent))]
fn expiring(seconds: f64, days: i64, total: Option<f64>, percent: i64) -> bool {
    alerts::expiring(seconds, days, total, percent)
}

#[pyfunction]
fn quiet_release(hour: u8, start: i64, end: i64) -> Option<(u8, bool)> {
    alerts::quiet_release(hour, start, end)
}

#[pyfunction]
fn after_percent(price: i64, percent: i64) -> i128 {
    pricing::after_percent(price, percent)
}

#[pyfunction(signature=(amount,fixed,value,cap))]
fn code_discount(amount: i64, fixed: bool, value: i64, cap: Option<i64>) -> i64 {
    let code = if fixed {
        pricing::Discount::Fixed(value)
    } else {
        pricing::Discount::Percent(value)
    };
    pricing::code_discount(amount, code, cap)
}

#[pyfunction]
fn policy(
    kind: &str,
    mode: &str,
    queued: bool,
    lapsed: bool,
    carry: bool,
) -> Option<(&'static str, &'static str, bool)> {
    renewal::policy(kind, mode, queued, lapsed, carry).map(|p| (p.0.label(), p.1.label(), p.2))
}

#[pyfunction]
fn volume(
    rule: &str,
    reset: bool,
    limit: i64,
    used: i64,
    purchased: i64,
    addon: bool,
) -> PyResult<(Option<i128>, bool)> {
    use renewal::Rule;
    let change = match rule {
        "keep" => Rule::Keep,
        "reset" => Rule::Reset,
        "append" => Rule::Append,
        _ => return Err(PyValueError::new_err("unknown volume rule")),
    };
    Ok(renewal::volume(
        change, reset, limit, used, purchased, addon,
    ))
}

#[pyfunction(signature=(current,wanted))]
fn allowed(current: Option<&str>, wanted: &str) -> bool {
    renewal::allowed(current, wanted)
}

#[pymodule]
fn _pauru(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(low_volume, m)?)?;
    m.add_function(wrap_pyfunction!(expiring, m)?)?;
    m.add_function(wrap_pyfunction!(quiet_release, m)?)?;
    m.add_function(wrap_pyfunction!(after_percent, m)?)?;
    m.add_function(wrap_pyfunction!(code_discount, m)?)?;
    m.add_function(wrap_pyfunction!(policy, m)?)?;
    m.add_function(wrap_pyfunction!(volume, m)?)?;
    m.add_function(wrap_pyfunction!(allowed, m)?)?;
    Ok(())
}
