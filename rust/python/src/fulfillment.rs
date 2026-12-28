//! Work on detached order records. Python reassigns the JSON column only after success.
use pauru_core::renewal;
use pyo3::{
    prelude::*,
    types::{PyDict, PyList},
};

fn clip(text: &str) -> String {
    text.chars().take(200).collect()
}

fn history(data: &Bound<'_, PyDict>, entry: &Bound<'_, PyDict>) -> PyResult<()> {
    let next = PyList::empty(data.py());
    if let Some(old) = data.get_item("history")?.filter(|v| !v.is_none()) {
        let entries = old.cast::<PyList>()?;
        for entry in entries.iter().skip(entries.len().saturating_sub(19)) {
            next.append(entry)?;
        }
    }
    next.append(entry)?;
    data.set_item("history", next)
}
fn event(data: &Bound<'_, PyDict>, at: &str, label: &str) -> PyResult<()> {
    let entry = PyDict::new(data.py());
    entry.set_item("at", at)?;
    entry.set_item("event", label)?;
    history(data, &entry)
}
fn increment<'py>(data: &Bound<'py, PyDict>, key: &str) -> PyResult<Bound<'py, PyAny>> {
    let py = data.py();
    let value = data
        .get_item(key)?
        .unwrap_or_else(|| py.None().into_bound(py));
    let n = if value.is_truthy()? {
        py.get_type::<pyo3::types::PyInt>()
            .call1((value,))?
            .add(1)?
    } else {
        1i64.into_pyobject(py)?.into_any()
    };
    data.set_item(key, &n)?;
    Ok(n)
}
#[pyfunction]
fn flow_attempt(data: &Bound<'_, PyDict>, panel: i64, username: &str, at: &str) -> PyResult<()> {
    data.set_item("state", "attempted")?;
    data.set_item("panel_id", panel)?;
    data.set_item("username", username)?;
    data.set_item("attempted_at", at)?;
    increment(data, "attempts")?;
    data.set_item("parked", false)?;
    event(data, at, "create requested")
}
#[pyfunction]
fn flow_confirm(data: &Bound<'_, PyDict>, at: &str) -> PyResult<()> {
    if data.is_empty() {
        return Ok(());
    }
    data.set_item("state", "confirmed")?;
    data.set_item("parked", false)?;
    event(data, at, "account confirmed")
}
#[pyfunction]
fn flow_absent(data: &Bound<'_, PyDict>, at: &str) -> PyResult<()> {
    data.set_item("state", "absent")?;
    data.set_item("parked", false)?;
    event(data, at, "account not found on the panel")
}
#[pyfunction]
fn flow_renew_park(data: &Bound<'_, PyDict>, reason: &str, at: &str) -> PyResult<()> {
    data.set_item("parked", true)?;
    data.set_item("parked_reason", clip(reason))?;
    data.set_item("parked_at", at)
}
#[pyfunction]
fn flow_create_park(data: &Bound<'_, PyDict>, reason: &str, at: &str) -> PyResult<()> {
    flow_renew_park(data, reason, at)?;
    event(data, at, "parked")
}
#[pyfunction]
fn flow_unpark(data: &Bound<'_, PyDict>) -> PyResult<()> {
    data.set_item("parked", false)
}
#[pyfunction]
fn flow_check<'py>(
    data: &Bound<'py, PyDict>,
    outcome: &str,
    at: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let checks = increment(data, "checks")?;
    data.set_item("last_check", clip(outcome))?;
    data.set_item("last_check_at", at)?;
    Ok(checks)
}
#[pyfunction]
fn flow_resume<'py>(data: &Bound<'py, PyDict>, at: &str) -> PyResult<Bound<'py, PyAny>> {
    let resumes = increment(data, "resumes")?;
    event(data, at, "found on the panel; provisioning resumed")?;
    Ok(resumes)
}
#[pyfunction]
fn flow_move(
    data: &Bound<'_, PyDict>,
    current: &str,
    new: &str,
    at: &str,
    note: &str,
) -> PyResult<bool> {
    if !renewal::allowed((!current.is_empty()).then_some(current), new) {
        return Ok(false);
    }
    let entry = PyDict::new(data.py());
    entry.set_item("state", new)?;
    entry.set_item("at", at)?;
    if !note.is_empty() {
        entry.set_item("note", clip(note))?
    }
    history(data, &entry)?;
    data.set_item("state", new)?;
    data.set_item("parked", false)?;
    if new == "running" {
        increment(data, "attempts")?;
    }
    Ok(true)
}
#[pyfunction]
fn flow_create_state(value: &str) -> Option<&str> {
    pauru_core::fulfillment::create_state(value)
}
#[pyfunction]
fn flow_create_refund(kind: &str, state: &str) -> bool {
    pauru_core::fulfillment::create_refund(kind, state)
}
#[pyfunction]
fn flow_renewal_state(value: &str) -> Option<&str> {
    pauru_core::fulfillment::renewal_state(value)
}
#[pyfunction]
fn flow_settled(state: &str) -> bool {
    pauru_core::fulfillment::settled(state)
}
#[pyfunction]
fn flow_renewal_refund(kind: &str, state: &str, target: bool, untracked: bool) -> bool {
    pauru_core::fulfillment::renewal_refund(kind, state, target, untracked)
}
#[pyfunction]
fn flow_untracked(reset: bool, done: bool, attempted: bool, protocol: bool) -> bool {
    pauru_core::fulfillment::untracked(reset, done, attempted, protocol)
}
#[pyfunction]
fn flow_pending(attempted: bool, done: bool) -> bool {
    pauru_core::fulfillment::pending(attempted, done)
}
#[pyfunction]
fn flow_verify_enabled(disabled: bool, driver: bool) -> bool {
    pauru_core::fulfillment::verify_enabled(disabled, driver)
}
#[pyfunction]
fn flow_seen(same: bool, age: Option<i64>) -> bool {
    pauru_core::fulfillment::seen(same, age)
}
#[pyfunction]
fn flow_mask_ip(address: &str) -> String {
    pauru_core::fulfillment::mask_ip(address)
}
#[pyfunction]
fn flow_replaced(
    previous: Vec<String>,
    current: Vec<String>,
    limit: i64,
) -> (Vec<String>, Vec<String>) {
    pauru_core::fulfillment::replaced(previous, current, limit)
}
#[pyfunction]
fn flow_extras_enabled(enabled: bool, disabled: bool) -> bool {
    pauru_core::fulfillment::extras_enabled(enabled, disabled)
}
#[pyfunction]
fn flow_extras(prices: (i64, i64), volume: bool, days: bool) -> (Option<i64>, Option<i64>) {
    pauru_core::fulfillment::extras(prices, volume, days)
}
#[pyfunction]
fn flow_change(national: bool, requested: &str, capabilities: Vec<String>) -> bool {
    pauru_core::fulfillment::change(national, requested, capabilities)
}
#[pyfunction]
fn flow_custom_cost(
    base: i64,
    gb: i64,
    days: i64,
    gb_price: i64,
    day_price: i64,
    tariff: Option<i64>,
) -> Option<i64> {
    pauru_core::fulfillment::custom_cost(base, gb, days, gb_price, day_price, tariff)
}
#[pyfunction]
fn flow_trial_limits(
    panel: (i64, i64, i64, i64),
    defaults: (i64, i64, i64, i64),
) -> (i64, i64, i64, i64) {
    pauru_core::fulfillment::trial_limits(panel, defaults)
}
#[pyfunction]
fn flow_quota(value: i64) -> i64 {
    pauru_core::fulfillment::quota(value)
}
#[pyfunction]
fn flow_own(assigned: bool, mode: &str) -> bool {
    pauru_core::fulfillment::own(assigned, mode)
}
#[pyfunction]
fn flow_usable(status: &str, kind: &str) -> bool {
    pauru_core::fulfillment::usable(status, kind)
}
#[pyfunction]
fn flow_blocking(
    status: &str,
    expired: bool,
    data: i64,
    used: i64,
    users: i64,
    count: i64,
) -> String {
    pauru_core::fulfillment::blocking(status, expired, data, used, users, count)
}
#[pyfunction]
fn flow_notice(text: &str) -> String {
    pauru_core::fulfillment::notice(text)
}
#[pyfunction]
fn flow_accent_valid(text: &str) -> bool {
    pauru_core::fulfillment::accent_valid(text)
}
#[pyfunction]
fn flow_accent(text: &str) -> String {
    pauru_core::fulfillment::accent(text)
}
#[pyfunction]
fn flow_features(rights: Vec<String>, names: Vec<String>) -> Vec<String> {
    pauru_core::fulfillment::features(rights, names)
}
#[pyfunction]
fn flow_feature_right(rights: Vec<String>, feature: &str, on: bool) -> Vec<String> {
    pauru_core::fulfillment::feature_right(rights, feature, on)
}
#[pyfunction]
fn flow_bot_access(explicit: bool, parent: bool, open: bool) -> bool {
    pauru_core::fulfillment::bot_access(explicit, parent, open)
}
#[pyfunction]
fn flow_bot_right(rights: Vec<String>, on: bool) -> Vec<String> {
    pauru_core::fulfillment::bot_right(rights, on)
}
#[pyfunction]
fn flow_gateways(items: Vec<String>) -> Vec<String> {
    pauru_core::fulfillment::gateways(items)
}
#[pyfunction]
fn flow_groups(ids: Vec<String>, allowed: Vec<String>) -> Vec<usize> {
    pauru_core::fulfillment::groups(ids, allowed)
}
#[pyfunction]
fn flow_stock(text: &str) -> Vec<String> {
    pauru_core::fulfillment::stock(text)
}
#[pyfunction]
fn flow_integer(text: &str) -> Option<i64> {
    pauru_core::fulfillment::integer(text)
}
#[pyfunction]
fn flow_days_left(micros: i64) -> i64 {
    pauru_core::fulfillment::days_left(micros)
}
#[pyfunction]
fn flow_processing(queued: bool, volume: bool, until: bool, fixed: bool) -> String {
    pauru_core::fulfillment::processing(queued, volume, until, fixed)
}
#[pyfunction]
fn flow_dispute(status: &str, transaction: bool, amount: i64) -> Option<i64> {
    pauru_core::fulfillment::dispute(status, transaction, amount)
}
#[pyfunction]
fn flow_review(provider: &str, late: bool, disputed: bool) -> bool {
    pauru_core::fulfillment::review(provider, late, disputed)
}
#[pyfunction]
fn flow_rial(provider: &str, currency: &str) -> bool {
    pauru_core::fulfillment::rial(provider, currency)
}
#[pyfunction]
fn flow_payable(currency: &str, quoted: i64, amount: i64) -> i64 {
    pauru_core::fulfillment::payable(currency, quoted, amount)
}
#[pyfunction]
fn flow_wheel_expired(deadline: i64, now: i64) -> bool {
    pauru_core::fulfillment::wheel_expired(deadline, now)
}
#[pyfunction]
fn flow_gift_available(completed: bool, target: bool, until: f64, now: f64) -> bool {
    pauru_core::fulfillment::gift_available(completed, target, until, now)
}
#[pyfunction]
fn flow_unused(seconds: f64, days: i64, limit: i64, used: i64) -> f64 {
    pauru_core::fulfillment::unused(seconds, days, limit, used)
}
#[pyfunction]
fn flow_retail(cost: i64, markup: i64, fixed: Option<i64>) -> Option<i64> {
    pauru_core::fulfillment::retail(cost, markup, fixed)
}
pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(flow_attempt, m)?)?;
    m.add_function(wrap_pyfunction!(flow_confirm, m)?)?;
    m.add_function(wrap_pyfunction!(flow_absent, m)?)?;
    m.add_function(wrap_pyfunction!(flow_renew_park, m)?)?;
    m.add_function(wrap_pyfunction!(flow_create_park, m)?)?;
    m.add_function(wrap_pyfunction!(flow_unpark, m)?)?;
    m.add_function(wrap_pyfunction!(flow_check, m)?)?;
    m.add_function(wrap_pyfunction!(flow_resume, m)?)?;
    m.add_function(wrap_pyfunction!(flow_move, m)?)?;
    m.add_function(wrap_pyfunction!(flow_create_state, m)?)?;
    m.add_function(wrap_pyfunction!(flow_create_refund, m)?)?;
    m.add_function(wrap_pyfunction!(flow_renewal_state, m)?)?;
    m.add_function(wrap_pyfunction!(flow_settled, m)?)?;
    m.add_function(wrap_pyfunction!(flow_renewal_refund, m)?)?;
    m.add_function(wrap_pyfunction!(flow_untracked, m)?)?;
    m.add_function(wrap_pyfunction!(flow_pending, m)?)?;
    m.add_function(wrap_pyfunction!(flow_verify_enabled, m)?)?;
    m.add_function(wrap_pyfunction!(flow_seen, m)?)?;
    m.add_function(wrap_pyfunction!(flow_mask_ip, m)?)?;
    m.add_function(wrap_pyfunction!(flow_replaced, m)?)?;
    m.add_function(wrap_pyfunction!(flow_extras_enabled, m)?)?;
    m.add_function(wrap_pyfunction!(flow_extras, m)?)?;
    m.add_function(wrap_pyfunction!(flow_change, m)?)?;
    m.add_function(wrap_pyfunction!(flow_custom_cost, m)?)?;
    m.add_function(wrap_pyfunction!(flow_trial_limits, m)?)?;
    m.add_function(wrap_pyfunction!(flow_quota, m)?)?;
    m.add_function(wrap_pyfunction!(flow_own, m)?)?;
    m.add_function(wrap_pyfunction!(flow_usable, m)?)?;
    m.add_function(wrap_pyfunction!(flow_blocking, m)?)?;
    m.add_function(wrap_pyfunction!(flow_notice, m)?)?;
    m.add_function(wrap_pyfunction!(flow_accent_valid, m)?)?;
    m.add_function(wrap_pyfunction!(flow_accent, m)?)?;
    m.add_function(wrap_pyfunction!(flow_features, m)?)?;
    m.add_function(wrap_pyfunction!(flow_feature_right, m)?)?;
    m.add_function(wrap_pyfunction!(flow_bot_access, m)?)?;
    m.add_function(wrap_pyfunction!(flow_bot_right, m)?)?;
    m.add_function(wrap_pyfunction!(flow_gateways, m)?)?;
    m.add_function(wrap_pyfunction!(flow_groups, m)?)?;
    m.add_function(wrap_pyfunction!(flow_stock, m)?)?;
    m.add_function(wrap_pyfunction!(flow_integer, m)?)?;
    m.add_function(wrap_pyfunction!(flow_days_left, m)?)?;
    m.add_function(wrap_pyfunction!(flow_processing, m)?)?;
    m.add_function(wrap_pyfunction!(flow_dispute, m)?)?;
    m.add_function(wrap_pyfunction!(flow_review, m)?)?;
    m.add_function(wrap_pyfunction!(flow_rial, m)?)?;
    m.add_function(wrap_pyfunction!(flow_payable, m)?)?;
    m.add_function(wrap_pyfunction!(flow_wheel_expired, m)?)?;
    m.add_function(wrap_pyfunction!(flow_gift_available, m)?)?;
    m.add_function(wrap_pyfunction!(flow_unused, m)?)?;
    m.add_function(wrap_pyfunction!(flow_retail, m)?)?;
    Ok(())
}
