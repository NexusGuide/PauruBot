//! Order reconciliation, checkout, access and delivery rules.
use std::collections::{BTreeSet, HashSet};
use std::net::IpAddr;
pub fn create_state(value: &str) -> Option<&str> {
    matches!(value, "attempted" | "absent" | "confirmed").then_some(value)
}
pub fn create_refund(kind: &str, state: &str) -> bool {
    !matches!(kind, "purchase" | "trial" | "move") || state != "attempted"
}
pub fn renewal_state(value: &str) -> Option<&str> {
    matches!(
        value,
        "pending" | "running" | "uncertain" | "applied" | "failed" | "reconciled"
    )
    .then_some(value)
}
pub fn settled(state: &str) -> bool {
    matches!(state, "applied" | "reconciled")
}
pub fn renewal_refund(kind: &str, state: &str, target: bool, untracked: bool) -> bool {
    if !matches!(kind, "renew" | "upgrade" | "extra_volume" | "extra_days") {
        return true;
    }
    if target && (state.is_empty() || untracked) {
        return false;
    }
    matches!(state, "" | "pending" | "failed")
}
pub fn untracked(reset: bool, done: bool, attempted: bool, protocol: bool) -> bool {
    reset && !done && !attempted && !protocol
}
pub fn pending(attempted: bool, done: bool) -> bool {
    attempted && !done
}
pub fn verify_enabled(disabled: bool, driver: bool) -> bool {
    !disabled && driver
}
pub fn seen(same: bool, age: Option<i64>) -> bool {
    age.is_none_or(|a| a > 0 && (!same || a >= 600_000_000))
}
pub fn mask_ip(address: &str) -> String {
    match address.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            let [a, b, c, _] = ip.octets();
            format!("{a}.{b}.{c}.x")
        }
        Ok(IpAddr::V6(ip)) => {
            let s = ip.segments();
            format!("{:04x}:{:04x}:{:04x}:…", s[0], s[1], s[2])
        }
        Err(_) => "?".into(),
    }
}
pub fn replaced(
    previous: Vec<String>,
    current: Vec<String>,
    limit: i64,
) -> (Vec<String>, Vec<String>) {
    if previous.is_empty() || previous.len().min(current.len()) < limit.max(0) as usize {
        return Default::default();
    }
    fn diff(a: &[String], b: &[String]) -> Vec<String> {
        let set: HashSet<_> = b.iter().collect();
        a.iter().filter(|v| !set.contains(v)).cloned().collect()
    }
    let dropped = diff(&previous, &current);
    if dropped.is_empty() {
        return Default::default();
    }
    let added = diff(&current, &previous);
    if added.is_empty() {
        return Default::default();
    }
    (dropped, added)
}
pub fn extras_enabled(enabled: bool, disabled: bool) -> bool {
    enabled && !disabled
}
pub fn extras(prices: (i64, i64), volume: bool, days: bool) -> (Option<i64>, Option<i64>) {
    (volume.then_some(prices.0), days.then_some(prices.1))
}
pub fn change(national: bool, requested: &str, capabilities: Vec<String>) -> bool {
    if national {
        requested == "renew"
    } else {
        capabilities.iter().any(|c| c == requested)
    }
}
pub fn custom_cost(
    base: i64,
    gb: i64,
    days: i64,
    gb_price: i64,
    day_price: i64,
    tariff: Option<i64>,
) -> Option<i64> {
    let variable = match tariff {
        Some(t) => t,
        None => gb
            .checked_mul(gb_price)?
            .checked_add(days.checked_mul(day_price)?)?,
    };
    let price = base.checked_add(variable)?;
    if price.unsigned_abs() > 1 << 53 {
        return None;
    }
    Some(((price as f64 / 100.).round_ties_even() as i64) * 100)
}
pub fn trial_limits(
    panel: (i64, i64, i64, i64),
    defaults: (i64, i64, i64, i64),
) -> (i64, i64, i64, i64) {
    let pair = |a: i64, b: i64, c: i64, d: i64| {
        if a > 0 || b > 0 {
            (a.max(0), b.max(0))
        } else {
            (c.max(1), d.max(0))
        }
    };
    let (days, hours) = pair(panel.0, panel.1, defaults.0, defaults.1);
    let (gb, mb) = pair(panel.2, panel.3, defaults.2, defaults.3);
    (days, hours, gb, mb)
}
pub fn quota(value: i64) -> i64 {
    value.max(0)
}
pub fn own(assigned: bool, mode: &str) -> bool {
    assigned || mode == "partner_panels"
}
pub fn usable(status: &str, kind: &str) -> bool {
    status == "active" && kind == "pasarguard"
}
pub fn blocking(
    status: &str,
    expired: bool,
    data: i64,
    used: i64,
    users: i64,
    count: i64,
) -> String {
    if status == "deleted" {
        "inactive"
    } else if status == "expired" || expired {
        "expired"
    } else if status != "active" {
        "inactive"
    } else if data != 0 && used >= data {
        "traffic_full"
    } else if users != 0 && count >= users {
        "users_full"
    } else {
        ""
    }
    .into()
}
fn whitespace(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}')
}
pub fn notice(text: &str) -> String {
    text.split(whitespace)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(300)
        .collect()
}
pub fn accent_valid(text: &str) -> bool {
    matches!(text, "" | "green" | "purple" | "orange" | "rose" | "teal")
        || text.len() == 7
            && text.starts_with('#')
            && text[1..].bytes().all(|b| b.is_ascii_hexdigit())
}
pub fn accent(text: &str) -> String {
    if accent_valid(text) {
        text.to_ascii_lowercase()
    } else {
        String::new()
    }
}
pub fn features(rights: Vec<String>, names: Vec<String>) -> Vec<String> {
    let rights: HashSet<_> = rights.into_iter().collect();
    names
        .into_iter()
        .filter(|n| rights.contains(&format!("resale.{n}")))
        .collect()
}
fn change_right(rights: Vec<String>, key: String, on: bool) -> Vec<String> {
    let mut set: BTreeSet<_> = rights.into_iter().collect();
    if on {
        set.insert(key);
    } else {
        set.remove(&key);
    }
    set.into_iter().collect()
}
pub fn feature_right(rights: Vec<String>, feature: &str, on: bool) -> Vec<String> {
    change_right(rights, format!("resale.{feature}"), on)
}
pub fn bot_access(explicit: bool, parent: bool, open: bool) -> bool {
    explicit || !parent && open
}
pub fn bot_right(rights: Vec<String>, on: bool) -> Vec<String> {
    change_right(rights, "resellers.bot".into(), on)
}
pub fn gateways(items: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    items
        .iter()
        .map(|s| s.trim_matches(whitespace).to_lowercase())
        .filter(|s| !s.is_empty() && s != "card" && seen.insert(s.clone()))
        .collect()
}
pub fn groups(ids: Vec<String>, allowed: Vec<String>) -> Vec<usize> {
    let set: HashSet<_> = allowed
        .iter()
        .map(|s| s.trim_matches(whitespace))
        .filter(|s| !s.is_empty())
        .collect();
    ids.iter()
        .enumerate()
        .filter(|(_, id)| set.is_empty() || set.contains(id.trim_matches(whitespace)))
        .map(|(i, _)| i)
        .collect()
}
pub fn stock(text: &str) -> Vec<String> {
    let clean = text.replace("\r\n", "\n");
    let clean = clean.trim_matches(whitespace);
    clean
        .split(if clean.contains("\n\n") { "\n\n" } else { "\n" })
        .map(|s| s.trim_matches(whitespace))
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}
pub fn integer(text: &str) -> Option<i64> {
    let value = crate::display::latin(text)
        .trim_matches(whitespace)
        .replace([',', '٬', ' '], "");
    if value.len() > 15 || value.starts_with('+') {
        None
    } else {
        value.parse().ok()
    }
}
pub fn days_left(micros: i64) -> i64 {
    if micros <= 0 {
        0
    } else {
        1 + (micros - 1) / 86_400_000_000
    }
}
pub fn processing(queued: bool, volume: bool, until: bool, fixed: bool) -> String {
    if queued && volume {
        "renew_volume_wait"
    } else if queued && until {
        if fixed { "renew_fixed" } else { "renew_queued" }
    } else {
        "order_processing"
    }
    .into()
}
pub fn dispute(status: &str, transaction: bool, amount: i64) -> Option<i64> {
    (status == "disputed" && transaction && amount > 0).then_some(amount)
}
pub fn review(provider: &str, late: bool, disputed: bool) -> bool {
    provider == "card" || late || disputed
}
pub fn rial(provider: &str, currency: &str) -> bool {
    matches!(provider, "bbc" | "cardpay") && currency == "IRR"
}
pub fn payable(currency: &str, quoted: i64, amount: i64) -> i64 {
    match currency {
        "IRT" if quoted != 0 => quoted,
        "IRR" if quoted != 0 => quoted.div_euclid(10),
        _ => amount,
    }
}
pub fn wheel_expired(deadline: i64, now: i64) -> bool {
    deadline != 0 && deadline <= now
}
pub fn gift_available(completed: bool, target: bool, until: f64, now: f64) -> bool {
    completed && !target && (until == 0. || until > now)
}
pub fn unused(seconds: f64, days: i64, limit: i64, used: i64) -> f64 {
    let time = (days > 0).then(|| (seconds / (days as f64 * 86400.)).clamp(0., 1.));
    let data = (limit != 0).then(|| {
        ((i128::from(limit) - i128::from(used)).max(0) as f64 / limit as f64).clamp(0., 1.)
    });
    match (time, data) {
        (Some(t), Some(d)) => t.min(d),
        (Some(t), _) => t,
        (_, Some(d)) => d,
        _ => 0.,
    }
}
pub fn retail(cost: i64, markup: i64, fixed: Option<i64>) -> Option<i64> {
    if let Some(price) = fixed {
        return Some(price.max(cost));
    }
    let numerator = cost.checked_mul(markup.checked_add(100)?)?;
    if numerator.unsigned_abs() > 1 << 53 {
        return None;
    }
    Some(cost.max(((numerator as f64 / 100. / 100.).round_ties_even() as i64) * 100))
}
