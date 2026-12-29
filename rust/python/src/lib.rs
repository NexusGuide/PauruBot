use pauru_core::{alerts, pricing, renewal, verification};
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

#[pyfunction(signature=(rule,remaining,days,addon))]
fn expiry(
    rule: &str,
    remaining: Option<i64>,
    days: i64,
    addon: bool,
) -> PyResult<(bool, Option<i128>)> {
    use renewal::Rule;
    let change = match rule {
        "keep" => Rule::Keep,
        "reset" => Rule::Reset,
        "append" => Rule::Append,
        _ => return Err(PyValueError::new_err("unknown expiry rule")),
    };
    Ok(renewal::expiry(change, remaining, days, addon))
}
type Stored = (bool, Option<i64>, Option<i64>, Option<i128>, bool, i128);
type Remote = (bool, bool, Option<i64>, i128, i128);
#[pyfunction]
fn verify(target: Stored, observed: Remote) -> Vec<&'static str> {
    let (set_expire, expiry, previous, limit, reset, used_before) = target;
    let target = verification::Target {
        set_expire,
        expiry,
        previous,
        limit,
        reset,
        used_before,
    };
    let (disabled, limits_known, expiry, limit, used) = observed;
    verification::verify(
        target,
        verification::Observed {
            disabled,
            limits_known,
            expiry,
            limit,
            used,
        },
    )
}
#[pyfunction]
fn reset_confirmed(reset: bool, known: bool, before: i128, used: i128) -> bool {
    verification::reset_confirmed(reset, known, before, used)
}

#[pyfunction]
fn money(n: i64) -> String {
    pauru_core::display::money(n)
}
#[pyfunction]
fn latin(s: &str) -> String {
    pauru_core::display::latin(s)
}
#[pyfunction]
fn size(n: f64) -> String {
    pauru_core::display::size(n)
}
#[pyfunction]
fn jalali(y: i32, m: i32, d: i32) -> Option<(i32, i32, i32)> {
    pauru_core::display::jalali(y, m, d)
}
#[pyfunction]
fn menu_mode(request: &str, mini: bool) -> &'static str {
    pauru_core::menu::mode(request, mini)
}
type Features = (
    bool,
    bool,
    bool,
    bool,
    bool,
    bool,
    bool,
    bool,
    bool,
    bool,
    bool,
    usize,
);
#[pyfunction]
fn available(flags: Features) -> Vec<&'static str> {
    let (
        own,
        trial,
        used,
        hide_used,
        referral,
        apps,
        wheel,
        lottery,
        accounts,
        https,
        miniapp,
        languages,
    ) = flags;
    pauru_core::menu::Options {
        own,
        trial,
        used,
        hide_used,
        referral,
        apps,
        wheel,
        lottery,
        accounts,
        https,
        miniapp,
        languages,
    }
    .available()
}
#[pyfunction]
fn amount_due(amount: i64, balance: i64) -> i128 {
    pauru_core::payments::due(amount, balance)
}
#[pyfunction]
fn stars_for(amount: i64, rate: i64) -> i64 {
    pauru_core::payments::stars(amount, rate)
}
#[pyfunction]
fn bonus_for(provider: &str, amount: i64, rules: Vec<pauru_core::payments::Tier>) -> i128 {
    pauru_core::payments::bonus(provider, amount, &rules)
}
#[pyfunction(signature=(status,provider,late,disputed_amount,mismatch,fulfilled))]
fn payment_review(
    status: &str,
    provider: &str,
    late: bool,
    disputed_amount: Option<i64>,
    mismatch: bool,
    fulfilled: bool,
) -> (Option<i64>, bool, bool, bool) {
    let r =
        pauru_core::payments::review(status, provider, late, disputed_amount, mismatch, fulfilled);
    (r.credit, r.manual, r.awaiting, r.voidable)
}
#[pymodule]
fn _pauru(m: &Bound<'_, PyModule>) -> PyResult<()> {
    operations::register(m)?;
    fulfillment::register(m)?;
    keyboards::register(m)?;
    m.add_function(wrap_pyfunction!(partner_floor, m)?)?;
    m.add_function(wrap_pyfunction!(partner_starter, m)?)?;
    m.add_function(wrap_pyfunction!(partner_percent, m)?)?;
    m.add_function(wrap_pyfunction!(partner_share, m)?)?;
    m.add_function(wrap_pyfunction!(partner_trial, m)?)?;
    m.add_function(wrap_pyfunction!(partner_pause, m)?)?;
    m.add_function(wrap_pyfunction!(menu_layout, m)?)?;
    m.add_function(wrap_pyfunction!(menu_styles, m)?)?;
    m.add_function(wrap_pyfunction!(menu_help, m)?)?;
    m.add_function(wrap_pyfunction!(message_text, m)?)?;
    m.add_function(wrap_pyfunction!(message_render, m)?)?;
    m.add_function(wrap_pyfunction!(message_table, m)?)?;
    m.add_function(wrap_pyfunction!(setting_check, m)?)?;
    m.add_function(wrap_pyfunction!(setting_coerce, m)?)?;
    m.add_function(wrap_pyfunction!(amount_due, m)?)?;
    m.add_function(wrap_pyfunction!(stars_for, m)?)?;
    m.add_function(wrap_pyfunction!(bonus_for, m)?)?;
    m.add_function(wrap_pyfunction!(payment_review, m)?)?;
    m.add_function(wrap_pyfunction!(grants, m)?)?;
    m.add_function(wrap_pyfunction!(valid_staff, m)?)?;
    m.add_function(wrap_pyfunction!(job_backoff, m)?)?;
    m.add_function(wrap_pyfunction!(retry_delay, m)?)?;
    m.add_function(wrap_pyfunction!(ledger_merge, m)?)?;
    m.add_function(wrap_pyfunction!(ledger_project, m)?)?;
    m.add_function(wrap_pyfunction!(pause_action, m)?)?;
    m.add_function(wrap_pyfunction!(low_volume, m)?)?;
    m.add_function(wrap_pyfunction!(expiring, m)?)?;
    m.add_function(wrap_pyfunction!(quiet_release, m)?)?;
    m.add_function(wrap_pyfunction!(after_percent, m)?)?;
    m.add_function(wrap_pyfunction!(code_discount, m)?)?;
    m.add_function(wrap_pyfunction!(policy, m)?)?;
    m.add_function(wrap_pyfunction!(volume, m)?)?;
    m.add_function(wrap_pyfunction!(allowed, m)?)?;
    m.add_function(wrap_pyfunction!(expiry, m)?)?;
    m.add_function(wrap_pyfunction!(verify, m)?)?;
    m.add_function(wrap_pyfunction!(reset_confirmed, m)?)?;
    m.add_function(wrap_pyfunction!(money, m)?)?;
    m.add_function(wrap_pyfunction!(latin, m)?)?;
    m.add_function(wrap_pyfunction!(size, m)?)?;
    m.add_function(wrap_pyfunction!(jalali, m)?)?;
    m.add_function(wrap_pyfunction!(menu_mode, m)?)?;
    m.add_function(wrap_pyfunction!(available, m)?)?;
    Ok(())
}

#[pyfunction]
fn pause_action(
    snapshot: (i64, i64, bool, bool, bool, i64),
    now: i64,
    status: &str,
    expiry: i64,
) -> &'static str {
    use pauru_core::pause::{Action::*, Snapshot};
    let (original, until, prepared, held, vacation, remaining) = snapshot;
    match (Snapshot {
        original,
        until,
        prepared,
        held,
        vacation,
        remaining,
    })
    .next(now, status, expiry)
    {
        Wait => "wait",
        Cancel => "cancel",
        Prepare => "prepare",
        Disable => "disable",
        Held => "held",
        Enable => "enable",
        Restore => "restore",
        Verify => "verify",
    }
}

use pauru_core::ledger::{self, Account, Line};
#[pyfunction]
fn ledger_merge(lines: Vec<Line>) -> PyResult<Vec<Line>> {
    ledger::merge(&lines).map_err(|e| PyValueError::new_err(e.message()))
}
type Projection = (Vec<Line>, Option<(i64, i64, i128)>);
#[pyfunction]
fn ledger_project(shop: i64, merged: Vec<Line>, accounts: Vec<Account>) -> PyResult<Projection> {
    match ledger::project(shop, &merged, &accounts) {
        Ok(lines) => Ok((lines, None)),
        Err(ledger::Error::Insufficient(id, balance, required)) => {
            Ok((vec![], Some((id, balance, required))))
        }
        Err(e) => Err(PyValueError::new_err(e.message())),
    }
}
#[pyfunction]
fn retry_delay(
    attempt: i32,
    maximum: i32,
    retry: bool,
    config: bool,
    after: f64,
    backoff: f64,
) -> Option<f64> {
    pauru_core::retry::delay(attempt, maximum, retry, config, after, backoff)
}

#[pyfunction]
fn job_backoff(attempt: i32, jitter: f64) -> f64 {
    pauru_core::retry::backoff(attempt, jitter)
}
#[pyfunction]
#[pyo3(signature=(role,narrow,row=None))]
fn grants(role: &str, narrow: Option<Vec<String>>, row: Option<Vec<String>>) -> Vec<&'static str> {
    pauru_core::access::current_grants(role, row.as_deref(), narrow.as_deref())
}
#[pyfunction]
fn valid_staff(
    active: bool,
    shop: i64,
    version: i64,
    expected_shop: i64,
    expected_version: i64,
) -> bool {
    pauru_core::access::valid_staff(active, shop, version, expected_shop, expected_version)
}

use pauru_core::settings;
use pyo3::types::{PyBool, PyDict, PyInt, PyList, PyString};

#[pyfunction]
fn setting_coerce(key: &str, v: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let spec = settings::spec(key)
        .ok_or_else(|| PyValueError::new_err(format!("unknown setting {key}")))?;
    let py = v.py();
    if v.is_none() {
        return Ok(py.None());
    }
    let error = |msg: &str| PyValueError::new_err(format!("{key} expects {msg}"));
    match spec.kind.as_str() {
        "bool" => settings::boolean(&v.str()?.to_string())
            .map(|b| PyBool::new(py, b).to_owned().into_any().unbind())
            .ok_or_else(|| error("true/false")),
        "int" => {
            if v.is_instance_of::<PyBool>() {
                return Err(error("a number"));
            }
            if v.is_instance_of::<PyString>()
                && matches!(
                    v.str()?.to_string().trim().to_ascii_lowercase().as_str(),
                    "" | "none" | "null"
                )
            {
                return Ok(py.None());
            }
            py.get_type::<PyInt>()
                .call1((v,))
                .map(Bound::unbind)
                .map_err(|_| error("a number"))
        }
        "list" if !v.is_instance_of::<PyList>() => Err(error("a list")),
        "dict" if !v.is_instance_of::<PyDict>() => Err(error("an object")),
        "list" | "dict" => Ok(v.clone().unbind()),
        _ => Ok(v.str()?.into_any().unbind()),
    }
}

#[pyfunction]
fn setting_check(key: &str, v: &Bound<'_, PyAny>) -> PyResult<()> {
    if v.is_none() {
        return Ok(());
    }
    let check = if v.is_instance_of::<PyBool>() {
        Ok(())
    } else if v.is_instance_of::<PyInt>() {
        let n = v.extract::<i128>().unwrap_or_else(|_| {
            if v.lt(0).unwrap_or(false) {
                i128::MIN
            } else {
                i128::MAX
            }
        });
        settings::validate_number(key, n)
    } else if v.is_instance_of::<PyString>() {
        settings::validate_text(key, &v.str()?.to_string())
    } else if v.is_instance_of::<PyList>() || v.is_instance_of::<PyDict>() {
        let raw = v
            .py()
            .import("json")?
            .getattr("dumps")?
            .call1((v,))?
            .extract::<String>()?;
        settings::validate_collection(key, &raw)
    } else {
        Ok(())
    };
    check.map_err(PyValueError::new_err)
}

use pauru_core::messages;
#[pyfunction]
fn message_text(locale: &str, key: &str) -> String {
    messages::lookup(locale, key).into()
}
#[pyfunction]
fn message_render(template: &str, params: &Bound<'_, PyDict>) -> Option<String> {
    messages::render(template, |name| {
        let value = params.get_item(name).ok()??;
        if value.is_exact_instance_of::<PyString>()
            || value.is_exact_instance_of::<PyInt>()
            || value.is_exact_instance_of::<PyBool>()
            || value.is_none()
        {
            Some(value.str().ok()?.to_str().ok()?.into())
        } else {
            None
        }
    })
}
#[pyfunction]
fn message_table(
    rows: Vec<(String, String)>,
    title: &str,
    footer: &str,
    quote: bool,
) -> (String, String) {
    messages::table(&rows, title, footer, quote)
}

#[pyfunction]
fn menu_layout(rows: Vec<Vec<String>>) -> PyResult<Vec<Vec<String>>> {
    pauru_core::menu::layout(rows).map_err(PyValueError::new_err)
}
#[pyfunction]
fn menu_styles(
    entries: Vec<(String, String, String)>,
    labels: bool,
) -> PyResult<pauru_core::menu::Looks> {
    pauru_core::menu::styles(entries, labels).map_err(PyValueError::new_err)
}
#[pyfunction]
fn menu_help(
    entries: Vec<(String, String, String)>,
) -> PyResult<Vec<std::collections::HashMap<String, String>>> {
    pauru_core::menu::help(entries).map_err(PyValueError::new_err)
}

use pauru_core::partners;
#[pyfunction]
fn partner_floor(gb: partners::Axis, days: partners::Axis) -> PyResult<i128> {
    partners::floor(gb, days).map_err(PyValueError::new_err)
}
#[pyfunction]
fn partner_starter(floor: i64, parent: i64, markup: i64) -> i128 {
    partners::starter(floor, parent, markup)
}
#[pyfunction(signature=(base,kind,sales,tiers,renewal))]
fn partner_percent(
    base: i64,
    kind: &str,
    sales: i64,
    tiers: Vec<(i64, i64)>,
    renewal: Option<i64>,
) -> i64 {
    partners::percent(base, kind, sales, &tiers, renewal)
}
#[pyfunction]
fn partner_share(sale: i64, cost: i64, mode: &str, pct: i64) -> i128 {
    partners::share(sale, cost, mode, pct)
}
#[pyfunction]
fn partner_trial(
    allowed: bool,
    enabled: bool,
    request: (i64, i64, i64),
    limits: (i64, i64, i64),
) -> (bool, i64, i64, i64) {
    partners::trial(allowed, enabled, request, limits)
}
#[pyfunction]
fn partner_pause(trials: i64, paid: i64, min: i64, max: i64) -> bool {
    partners::pause(trials, paid, min, max)
}

mod fulfillment;
mod keyboards;
mod operations;
