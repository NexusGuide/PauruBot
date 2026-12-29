use pauru_core::keyboards::{self, Choices, Items, Rows};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
#[pyfunction]
fn kb_pack(prefix: &str, fields: Vec<String>) -> Option<String> {
    keyboards::pack(prefix, fields)
}
#[pyfunction]
fn kb_unpack(prefix: &str, value: &str, count: usize) -> Option<Vec<String>> {
    keyboards::unpack(prefix, value, count)
}
#[pyfunction]
fn kb_cancel() -> (String, bool) {
    keyboards::cancel()
}
#[pyfunction]
fn kb_share_phone() -> (String, bool) {
    keyboards::share_phone()
}
#[pyfunction]
fn kb_join(channels: Vec<(String, String)>) -> Rows {
    keyboards::join(channels)
}
#[pyfunction]
fn kb_terms(reseller: bool) -> Rows {
    keyboards::terms(reseller)
}
#[pyfunction]
fn kb_languages(codes: Vec<String>) -> PyResult<Rows> {
    if codes.iter().any(|s| s.contains(':')) {
        return Err(PyValueError::new_err("Invalid separator in callback field"));
    }
    Ok(keyboards::languages(codes))
}
#[pyfunction]
fn kb_single(text: String, data: String) -> Rows {
    keyboards::single(text, data)
}
#[pyfunction]
fn kb_url_button(text: String, url: String) -> Rows {
    keyboards::url_button(text, url)
}
#[pyfunction]
fn kb_back(label: String, data: String) -> Rows {
    keyboards::back(label, data)
}
#[pyfunction]
fn kb_trial_panels(items: Items) -> Rows {
    keyboards::trial_panels(items)
}
#[pyfunction]
fn kb_locations(items: Items) -> Rows {
    keyboards::locations(items)
}
#[pyfunction]
fn kb_categories(
    items: Items,
    loc: i64,
    other: bool,
    direct: i64,
    custom: bool,
    back: String,
) -> Rows {
    keyboards::categories(items, loc, other, direct, custom, back)
}
#[pyfunction]
fn kb_plan_title(title: String, emoji: String, badge: String) -> String {
    keyboards::plan_title(title, emoji, badge)
}
#[pyfunction]
fn kb_plans(items: Items, svc: i64, kind: String, custom: bool, back: String) -> PyResult<Rows> {
    if kind.contains(':') {
        return Err(PyValueError::new_err("Invalid separator in callback field"));
    }
    Ok(keyboards::plans(items, svc, kind, custom, back))
}
#[pyfunction]
fn kb_durations(items: Items, loc: i64, cat: i64, every: bool, custom: bool, back: String) -> Rows {
    keyboards::durations(items, loc, cat, every, custom, back)
}
#[pyfunction]
fn kb_checkout(
    order: i64,
    wallet: bool,
    methods: Vec<String>,
    discount: bool,
    bulk: i64,
) -> PyResult<Rows> {
    if methods.iter().any(|s| s.contains(':')) {
        return Err(PyValueError::new_err("Invalid separator in callback field"));
    }
    Ok(keyboards::checkout(order, wallet, methods, discount, bulk))
}
#[pyfunction]
fn kb_topup_methods(amount: i64, methods: Vec<String>) -> PyResult<Rows> {
    if methods.iter().any(|s| s.contains(':')) {
        return Err(PyValueError::new_err("Invalid separator in callback field"));
    }
    Ok(keyboards::topup_methods(amount, methods))
}
#[pyfunction]
fn kb_wallet(transfer: bool) -> Rows {
    keyboards::wallet(transfer)
}
#[pyfunction]
fn kb_amounts(items: Items) -> Rows {
    keyboards::amounts(items)
}
#[pyfunction]
fn kb_history(before: i64) -> Rows {
    keyboards::history(before)
}
#[pyfunction]
fn kb_guides(titles: Vec<String>) -> Rows {
    keyboards::guides(titles)
}
#[pyfunction]
fn kb_services(
    items: Items,
    columns: usize,
    page: i64,
    flags: (bool, bool, bool, bool, bool, bool),
    muted: Option<bool>,
) -> Rows {
    keyboards::services(items, columns, page, flags, muted)
}
#[pyfunction]
fn kb_back_to_services() -> Rows {
    keyboards::back_to_services()
}
#[pyfunction]
fn kb_service(
    id: i64,
    flags: (bool, bool, bool, bool, bool, bool, bool, bool, bool),
    muted: bool,
    link: String,
    auto: Option<bool>,
) -> Rows {
    keyboards::service(id, flags, muted, link, auto)
}
#[pyfunction]
fn kb_auto_renew(id: i64, plans: Choices, gb: Choices, days: Choices, disable: bool) -> Rows {
    keyboards::auto_renew(id, plans, gb, days, disable)
}
#[pyfunction]
fn kb_extra(id: i64, kind: String, packages: Items, options: Items) -> PyResult<Rows> {
    if kind.contains(':') {
        return Err(PyValueError::new_err("Invalid separator in callback field"));
    }
    Ok(keyboards::extra(id, kind, packages, options))
}
#[pyfunction]
fn kb_move_targets(id: i64, items: Items) -> Rows {
    keyboards::move_targets(id, items)
}
#[pyfunction]
fn kb_confirm(yes: String, no: String) -> Rows {
    keyboards::confirm(yes, no)
}
#[pyfunction]
fn kb_tickets(items: Items, faq: bool, intake: bool, url: String) -> Rows {
    keyboards::tickets(items, faq, intake, url)
}
#[pyfunction]
fn kb_faq(questions: Vec<String>, url: String) -> Rows {
    keyboards::faq(questions, url)
}
#[pyfunction]
fn kb_departments(items: Items) -> Rows {
    keyboards::departments(items)
}
#[pyfunction]
fn kb_ticket(id: i64, closed: bool, reopen: bool) -> Rows {
    keyboards::ticket(id, closed, reopen)
}
#[pyfunction]
fn kb_copy(items: Vec<(String, String)>) -> Rows {
    keyboards::copy(items)
}
#[pyfunction]
fn kb_controls(fields: Vec<(String, String, i64)>) -> PyResult<Rows> {
    if fields.iter().any(|(s, _, _)| s.contains(':')) {
        return Err(PyValueError::new_err("Invalid separator in callback field"));
    }
    Ok(keyboards::controls(fields))
}
#[pyfunction]
fn kb_page_shape(rows: i64, columns: i64) -> (i64, i64) {
    keyboards::page_shape(rows, columns)
}
pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(kb_pack, m)?)?;
    m.add_function(wrap_pyfunction!(kb_unpack, m)?)?;
    m.add_function(wrap_pyfunction!(kb_cancel, m)?)?;
    m.add_function(wrap_pyfunction!(kb_share_phone, m)?)?;
    m.add_function(wrap_pyfunction!(kb_join, m)?)?;
    m.add_function(wrap_pyfunction!(kb_terms, m)?)?;
    m.add_function(wrap_pyfunction!(kb_languages, m)?)?;
    m.add_function(wrap_pyfunction!(kb_single, m)?)?;
    m.add_function(wrap_pyfunction!(kb_url_button, m)?)?;
    m.add_function(wrap_pyfunction!(kb_back, m)?)?;
    m.add_function(wrap_pyfunction!(kb_trial_panels, m)?)?;
    m.add_function(wrap_pyfunction!(kb_locations, m)?)?;
    m.add_function(wrap_pyfunction!(kb_categories, m)?)?;
    m.add_function(wrap_pyfunction!(kb_plan_title, m)?)?;
    m.add_function(wrap_pyfunction!(kb_plans, m)?)?;
    m.add_function(wrap_pyfunction!(kb_durations, m)?)?;
    m.add_function(wrap_pyfunction!(kb_checkout, m)?)?;
    m.add_function(wrap_pyfunction!(kb_topup_methods, m)?)?;
    m.add_function(wrap_pyfunction!(kb_wallet, m)?)?;
    m.add_function(wrap_pyfunction!(kb_amounts, m)?)?;
    m.add_function(wrap_pyfunction!(kb_history, m)?)?;
    m.add_function(wrap_pyfunction!(kb_guides, m)?)?;
    m.add_function(wrap_pyfunction!(kb_services, m)?)?;
    m.add_function(wrap_pyfunction!(kb_back_to_services, m)?)?;
    m.add_function(wrap_pyfunction!(kb_service, m)?)?;
    m.add_function(wrap_pyfunction!(kb_auto_renew, m)?)?;
    m.add_function(wrap_pyfunction!(kb_extra, m)?)?;
    m.add_function(wrap_pyfunction!(kb_move_targets, m)?)?;
    m.add_function(wrap_pyfunction!(kb_confirm, m)?)?;
    m.add_function(wrap_pyfunction!(kb_tickets, m)?)?;
    m.add_function(wrap_pyfunction!(kb_faq, m)?)?;
    m.add_function(wrap_pyfunction!(kb_departments, m)?)?;
    m.add_function(wrap_pyfunction!(kb_ticket, m)?)?;
    m.add_function(wrap_pyfunction!(kb_copy, m)?)?;
    m.add_function(wrap_pyfunction!(kb_controls, m)?)?;
    m.add_function(wrap_pyfunction!(kb_page_shape, m)?)?;
    Ok(())
}
