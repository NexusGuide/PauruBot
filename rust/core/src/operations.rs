//! Side-effect-free decisions used by the bot, workers and shop checkout.
//! Signed durations here are exact microseconds. Money is in integer tomans.
const DAY: i64 = 86_400_000_000;
pub fn renewal_rule(mode: &str, plan: i64, gb: i64, days: i64) -> bool {
    match mode {
        "renew" => plan > 0,
        "extra" => gb > 0 || days > 0,
        _ => false,
    }
}
pub fn renewal_enabled(valid: bool, stopped: bool) -> bool {
    valid && !stopped
}
pub fn renewal_low(limit: i64, used: i64) -> bool {
    limit != 0 && limit.saturating_sub(used) <= 268_435_456.max((limit as f64 * 0.02) as i64)
}
pub fn renewal_ending(left: i64, lead: i64) -> bool {
    left <= lead
}
pub fn renewal_actions(
    status: &str,
    trial: bool,
    mode: &str,
    low: bool,
    late: bool,
    gb: i64,
    days: i64,
) -> Vec<(String, i64)> {
    if trial || !matches!(status, "active" | "limited" | "expired") {
        return vec![];
    }
    let low = low || status == "limited";
    let late = late || status == "expired";
    let mut items = vec![];
    if mode == "renew" && (low || late) {
        items.push(("renew".into(), 0))
    }
    if mode == "extra" {
        if low && gb > 0 {
            items.push(("extra_volume".into(), gb))
        }
        if late && days > 0 {
            items.push(("extra_days".into(), days))
        }
    }
    items
}
pub fn account_choices(plain: bool, packages: usize) -> Vec<i64> {
    let mut ids = Vec::new();
    if plain {
        ids.push(-1)
    }
    ids.extend((0..packages).map(|i| i as i64));
    ids
}
pub fn account_enabled(configured: bool, stopped: bool) -> bool {
    configured && !stopped
}
pub fn account_due(status: &str, ending: bool, limit: i64, used: i64) -> bool {
    matches!(status, "active" | "expired") && (ending || renewal_low(limit, used))
}
pub fn bulk_limit(limit: i64, restricted: bool, current: bool) -> i64 {
    if restricted && !current {
        0
    } else {
        limit.max(0)
    }
}
pub fn bulk_percent(count: i64, tiers: Vec<(i64, i64)>) -> i64 {
    tiers
        .into_iter()
        .filter(|(min, _)| count >= *min)
        .map(|(_, p)| p)
        .max()
        .unwrap_or(0)
}
pub fn upgrade_allowed(same: bool, price: i64, floor: i64) -> bool {
    !same && price > floor
}
pub fn extra_bounds(min: i64, max: i64, cap: i64) -> (i64, i64) {
    let cap = cap.max(1);
    let lo = min.clamp(1, cap);
    (lo, if max == 0 { cap } else { max.clamp(lo, cap) })
}
pub fn extra_choices(min: i64, max: i64, cap: i64, mut choices: Vec<i64>) -> Vec<i64> {
    let (lo, hi) = extra_bounds(min, max, cap);
    choices.retain(|n| (lo..=hi).contains(n));
    if min > 0 {
        choices.push(lo)
    }
    if max > 0 {
        choices.push(hi)
    }
    if choices.is_empty() {
        choices.push(lo)
    }
    choices.sort_unstable();
    choices.dedup();
    choices
}
pub fn renewal_window(delay: i64) -> bool {
    delay > 300_000_000 && delay <= 365 * DAY
}
pub fn due_now(status: &str, limit: i64, used: i64) -> bool {
    matches!(status, "limited" | "expired") || limit != 0 && used >= limit
}
pub fn account_audience(audience: &str, reseller: bool) -> bool {
    audience == "all" || (audience == "resellers") == reseller
}
pub fn account_custom(enabled: bool, day_price: i64, gb: i64, gb_price: i64) -> bool {
    enabled && day_price > 0 && (gb <= 0 || gb_price > 0)
}
pub fn account_days(day_price: i64, expires: bool) -> bool {
    expires && day_price > 0
}
pub fn account_url(dashboard: &str, base: &str) -> String {
    if dashboard.is_empty() {
        format!("{}/dashboard/", base.trim_end_matches('/'))
    } else {
        dashboard.into()
    }
}
pub fn child_discount(discount: i64, parent: i64) -> bool {
    (0..=parent).contains(&discount)
}
pub fn usage_cost(used: i64, price: i64) -> i128 {
    let units = i128::from(used.max(0)) * i128::from(price.max(0));
    (units + (1 << 30) - 1) >> 30
}
pub fn runway(balance: i64, debt: i64, spent: i64, window: i64) -> (i64, Option<f64>) {
    if spent <= 0 || window <= 0 {
        return (0, None);
    }
    let daily = 1 + (spent - 1) / window;
    let net = (i128::from(balance) - i128::from(debt)).max(0);
    (daily, Some(net as f64 / daily as f64))
}
pub fn metered(current: bool, usage: bool) -> bool {
    current && usage
}
pub fn referral_config(enabled: bool, mode: &str) -> bool {
    enabled && matches!(mode, "config" | "both")
}
pub fn referral_cash(mode: &str) -> bool {
    mode != "config"
}
pub fn referral_interval(n: i64) -> i64 {
    if (1..=1000).contains(&n) { n } else { 5 }
}
pub fn current_tier(thresholds: Vec<i64>, spent: i64) -> Option<usize> {
    thresholds
        .iter()
        .enumerate()
        .filter(|(_, t)| **t <= spent)
        .max_by_key(|(_, t)| **t)
        .map(|(i, _)| i)
}
pub fn next_tier(thresholds: Vec<i64>, spent: i64) -> Option<usize> {
    thresholds
        .iter()
        .enumerate()
        .filter(|(_, t)| **t > spent)
        .min_by_key(|(_, t)| **t)
        .map(|(i, _)| i)
}
pub fn dice_wins(style: &str, n: i64) -> bool {
    match style {
        "dice" | "darts" | "bowling" => n == 6,
        "basketball" => matches!(n, 4 | 5),
        "football" => (3..=5).contains(&n),
        "rps" => n == 1,
        "slot" => matches!(n, 1 | 22 | 43 | 64),
        _ => false,
    }
}
pub fn hand_result(player: i64, bot: i64) -> Option<i64> {
    if (0..3).contains(&player) && (0..3).contains(&bot) {
        Some((player - bot).rem_euclid(3))
    } else {
        None
    }
}
pub fn mask_name(name: &str) -> String {
    let s = name.trim();
    if s.chars().count() <= 2 {
        "***".into()
    } else {
        format!(
            "{}***{}",
            s.chars().next().unwrap(),
            s.chars().next_back().unwrap()
        )
    }
}
pub fn mask_id(id: i64) -> String {
    let s = id.unsigned_abs().to_string();
    if s.len() > 5 {
        format!("{}******", &s[..5])
    } else {
        "******".into()
    }
}
pub fn ticket_waiting(status: &str, has_customer: bool, staff_behind: bool) -> bool {
    status != "closed" && has_customer && staff_behind
}
pub fn ticket_priority(priority: &str) -> &'static str {
    match priority {
        "normal" => "high",
        "high" => "urgent",
        "urgent" => "low",
        _ => "normal",
    }
}
pub fn ticket_reopen(status: &str, days: i64, age: i64) -> bool {
    status == "closed" && (1..=90).contains(&days) && age < days * DAY
}
pub fn canned(text: &str, name: &str, id: &str) -> String {
    text.replace("{name}", name)
        .replace("{ticket}", id)
        .chars()
        .take(4000)
        .collect()
}
pub fn broadcast_schedule(delay: i64) -> bool {
    delay > 0 && delay <= 60 * DAY
}
pub fn broadcast_stop(status: &str, generation: i64, run: i64) -> bool {
    matches!(status, "done" | "canceled" | "paused") || generation != run
}
pub fn delivery_error(message: &str) -> &'static str {
    if message.to_lowercase().contains("blocked") {
        "blocked"
    } else {
        "deleted"
    }
}
pub fn broadcast_left(status: &str, total: i64, sent: i64, failed: i64, skipped: i64) -> i128 {
    if matches!(status, "done" | "canceled") {
        0
    } else {
        (i128::from(total) - i128::from(sent) - i128::from(failed) - i128::from(skipped)).max(0)
    }
}
pub fn phone(raw: &str) -> Option<String> {
    let digits: String = crate::display::latin(raw)
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    let s = digits.strip_prefix("00").unwrap_or(&digits);
    if s.len() == 11 && s.starts_with("09") {
        Some(format!("98{}", &s[1..]))
    } else if (7..=15).contains(&s.len()) {
        Some(s.into())
    } else {
        None
    }
}
pub fn phone_allowed(phone: &str, codes: Vec<String>) -> bool {
    codes.is_empty()
        || codes
            .iter()
            .any(|c| phone.starts_with(c.trim_start_matches('+')))
}
pub fn card_digits(raw: &str) -> String {
    crate::display::latin(raw)
        .chars()
        .filter(char::is_ascii_digit)
        .collect()
}
pub fn card_valid(number: &str) -> bool {
    if !number.is_ascii() {
        return false;
    }
    let mut total = 0usize;
    for (i, c) in number.bytes().rev().enumerate() {
        if !c.is_ascii_digit() {
            return false;
        }
        let mut n = usize::from(c - b'0');
        if i % 2 == 1 {
            n *= 2;
            if n > 9 {
                n -= 9
            }
        }
        total += n;
    }
    total.is_multiple_of(10)
}
pub fn card_mask(number: &str) -> String {
    let chars: Vec<_> = number.chars().collect();
    format!(
        "{}-{}**-****-{}",
        number.chars().take(4).collect::<String>(),
        number.chars().skip(4).take(2).collect::<String>(),
        chars[chars.len().saturating_sub(4)..]
            .iter()
            .collect::<String>()
    )
}
pub fn phone_mask(raw: &str) -> Option<String> {
    if raw.is_empty() {
        return None;
    }
    let s: String = raw.chars().filter(char::is_ascii_digit).collect();
    Some(format!(
        "••••{}",
        if s.len() >= 6 { &s[s.len() - 2..] } else { "" }
    ))
}
pub fn reseller_score(sales: i64, revenue: i64, complaints: i64) -> i128 {
    (10 * i128::from(sales) + i128::from(revenue.div_euclid(100_000)) - 20 * i128::from(complaints))
        .max(0)
}
pub fn member(status: &str, present: bool) -> bool {
    admin(status) || status == "member" || status == "restricted" && present
}
pub fn admin(status: &str) -> bool {
    matches!(status, "creator" | "administrator")
}
pub fn download_indices(key: &str, items: Vec<(String, String)>) -> Vec<usize> {
    let valid = |s: &str| {
        (1..=24).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    let (group, target) = match key.split_once('_') {
        Some((g, t)) if valid(t) => (g, Some(t)),
        Some(_) => return vec![],
        None => (key, None),
    };
    if !valid(group) {
        return vec![];
    }
    items
        .iter()
        .enumerate()
        .filter(|(_, (g, t))| g == group && target.is_none_or(|x| x == t))
        .map(|(i, _)| i)
        .collect()
}
