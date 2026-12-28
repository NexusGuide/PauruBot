use pyo3::prelude::*;
#[pyfunction]
fn op_renewal_rule(mode: &str, plan: i64, gb: i64, days: i64) -> bool {
    pauru_core::operations::renewal_rule(mode, plan, gb, days)
}
#[pyfunction]
fn op_renewal_enabled(valid: bool, stopped: bool) -> bool {
    pauru_core::operations::renewal_enabled(valid, stopped)
}
#[pyfunction]
fn op_renewal_low(limit: i64, used: i64) -> bool {
    pauru_core::operations::renewal_low(limit, used)
}
#[pyfunction]
fn op_renewal_ending(left: i64, lead: i64) -> bool {
    pauru_core::operations::renewal_ending(left, lead)
}
#[pyfunction]
fn op_renewal_actions(
    status: &str,
    trial: bool,
    mode: &str,
    low: bool,
    late: bool,
    gb: i64,
    days: i64,
) -> Vec<(String, i64)> {
    pauru_core::operations::renewal_actions(status, trial, mode, low, late, gb, days)
}
#[pyfunction]
fn op_account_choices(plain: bool, packages: usize) -> Vec<i64> {
    pauru_core::operations::account_choices(plain, packages)
}
#[pyfunction]
fn op_account_enabled(configured: bool, stopped: bool) -> bool {
    pauru_core::operations::account_enabled(configured, stopped)
}
#[pyfunction]
fn op_account_due(status: &str, ending: bool, limit: i64, used: i64) -> bool {
    pauru_core::operations::account_due(status, ending, limit, used)
}
#[pyfunction]
fn op_bulk_limit(limit: i64, restricted: bool, current: bool) -> i64 {
    pauru_core::operations::bulk_limit(limit, restricted, current)
}
#[pyfunction]
fn op_bulk_percent(count: i64, tiers: Vec<(i64, i64)>) -> i64 {
    pauru_core::operations::bulk_percent(count, tiers)
}
#[pyfunction]
fn op_upgrade_allowed(same: bool, price: i64, floor: i64) -> bool {
    pauru_core::operations::upgrade_allowed(same, price, floor)
}
#[pyfunction]
fn op_extra_bounds(min: i64, max: i64, cap: i64) -> (i64, i64) {
    pauru_core::operations::extra_bounds(min, max, cap)
}
#[pyfunction]
fn op_extra_choices(min: i64, max: i64, cap: i64, choices: Vec<i64>) -> Vec<i64> {
    pauru_core::operations::extra_choices(min, max, cap, choices)
}
#[pyfunction]
fn op_renewal_window(delay: i64) -> bool {
    pauru_core::operations::renewal_window(delay)
}
#[pyfunction]
fn op_due_now(status: &str, limit: i64, used: i64) -> bool {
    pauru_core::operations::due_now(status, limit, used)
}
#[pyfunction]
fn op_account_audience(audience: &str, reseller: bool) -> bool {
    pauru_core::operations::account_audience(audience, reseller)
}
#[pyfunction]
fn op_account_custom(enabled: bool, day_price: i64, gb: i64, gb_price: i64) -> bool {
    pauru_core::operations::account_custom(enabled, day_price, gb, gb_price)
}
#[pyfunction]
fn op_account_days(day_price: i64, expires: bool) -> bool {
    pauru_core::operations::account_days(day_price, expires)
}
#[pyfunction]
fn op_account_url(dashboard: &str, base: &str) -> String {
    pauru_core::operations::account_url(dashboard, base)
}
#[pyfunction]
fn op_child_discount(discount: i64, parent: i64) -> bool {
    pauru_core::operations::child_discount(discount, parent)
}
#[pyfunction]
fn op_usage_cost(used: i64, price: i64) -> i128 {
    pauru_core::operations::usage_cost(used, price)
}
#[pyfunction]
fn op_runway(balance: i64, debt: i64, spent: i64, window: i64) -> (i64, Option<f64>) {
    pauru_core::operations::runway(balance, debt, spent, window)
}
#[pyfunction]
fn op_metered(current: bool, usage: bool) -> bool {
    pauru_core::operations::metered(current, usage)
}
#[pyfunction]
fn op_referral_config(enabled: bool, mode: &str) -> bool {
    pauru_core::operations::referral_config(enabled, mode)
}
#[pyfunction]
fn op_referral_cash(mode: &str) -> bool {
    pauru_core::operations::referral_cash(mode)
}
#[pyfunction]
fn op_referral_interval(n: i64) -> i64 {
    pauru_core::operations::referral_interval(n)
}
#[pyfunction]
fn op_current_tier(thresholds: Vec<i64>, spent: i64) -> Option<usize> {
    pauru_core::operations::current_tier(thresholds, spent)
}
#[pyfunction]
fn op_next_tier(thresholds: Vec<i64>, spent: i64) -> Option<usize> {
    pauru_core::operations::next_tier(thresholds, spent)
}
#[pyfunction]
fn op_dice_wins(style: &str, n: i64) -> bool {
    pauru_core::operations::dice_wins(style, n)
}
#[pyfunction]
fn op_hand_result(player: i64, bot: i64) -> Option<i64> {
    pauru_core::operations::hand_result(player, bot)
}
#[pyfunction]
fn op_mask_name(name: &str) -> String {
    pauru_core::operations::mask_name(name)
}
#[pyfunction]
fn op_mask_id(id: i64) -> String {
    pauru_core::operations::mask_id(id)
}
#[pyfunction]
fn op_ticket_waiting(status: &str, has_customer: bool, staff_behind: bool) -> bool {
    pauru_core::operations::ticket_waiting(status, has_customer, staff_behind)
}
#[pyfunction]
fn op_ticket_priority(priority: &str) -> &'static str {
    pauru_core::operations::ticket_priority(priority)
}
#[pyfunction]
fn op_ticket_reopen(status: &str, days: i64, age: i64) -> bool {
    pauru_core::operations::ticket_reopen(status, days, age)
}
#[pyfunction]
fn op_canned(text: &str, name: &str, id: &str) -> String {
    pauru_core::operations::canned(text, name, id)
}
#[pyfunction]
fn op_broadcast_schedule(delay: i64) -> bool {
    pauru_core::operations::broadcast_schedule(delay)
}
#[pyfunction]
fn op_broadcast_stop(status: &str, generation: i64, run: i64) -> bool {
    pauru_core::operations::broadcast_stop(status, generation, run)
}
#[pyfunction]
fn op_delivery_error(message: &str) -> &'static str {
    pauru_core::operations::delivery_error(message)
}
#[pyfunction]
fn op_broadcast_left(status: &str, total: i64, sent: i64, failed: i64, skipped: i64) -> i128 {
    pauru_core::operations::broadcast_left(status, total, sent, failed, skipped)
}
#[pyfunction]
fn op_phone(raw: &str) -> Option<String> {
    pauru_core::operations::phone(raw)
}
#[pyfunction]
fn op_phone_allowed(phone: &str, codes: Vec<String>) -> bool {
    pauru_core::operations::phone_allowed(phone, codes)
}
#[pyfunction]
fn op_card_digits(raw: &str) -> String {
    pauru_core::operations::card_digits(raw)
}
#[pyfunction]
fn op_card_valid(number: &str) -> bool {
    pauru_core::operations::card_valid(number)
}
#[pyfunction]
fn op_card_mask(number: &str) -> String {
    pauru_core::operations::card_mask(number)
}
#[pyfunction]
fn op_phone_mask(raw: &str) -> Option<String> {
    pauru_core::operations::phone_mask(raw)
}
#[pyfunction]
fn op_reseller_score(sales: i64, revenue: i64, complaints: i64) -> i128 {
    pauru_core::operations::reseller_score(sales, revenue, complaints)
}
#[pyfunction]
fn op_member(status: &str, present: bool) -> bool {
    pauru_core::operations::member(status, present)
}
#[pyfunction]
fn op_admin(status: &str) -> bool {
    pauru_core::operations::admin(status)
}
#[pyfunction]
fn op_download_indices(key: &str, items: Vec<(String, String)>) -> Vec<usize> {
    pauru_core::operations::download_indices(key, items)
}
pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(op_renewal_rule, m)?)?;
    m.add_function(wrap_pyfunction!(op_renewal_enabled, m)?)?;
    m.add_function(wrap_pyfunction!(op_renewal_low, m)?)?;
    m.add_function(wrap_pyfunction!(op_renewal_ending, m)?)?;
    m.add_function(wrap_pyfunction!(op_renewal_actions, m)?)?;
    m.add_function(wrap_pyfunction!(op_account_choices, m)?)?;
    m.add_function(wrap_pyfunction!(op_account_enabled, m)?)?;
    m.add_function(wrap_pyfunction!(op_account_due, m)?)?;
    m.add_function(wrap_pyfunction!(op_bulk_limit, m)?)?;
    m.add_function(wrap_pyfunction!(op_bulk_percent, m)?)?;
    m.add_function(wrap_pyfunction!(op_upgrade_allowed, m)?)?;
    m.add_function(wrap_pyfunction!(op_extra_bounds, m)?)?;
    m.add_function(wrap_pyfunction!(op_extra_choices, m)?)?;
    m.add_function(wrap_pyfunction!(op_renewal_window, m)?)?;
    m.add_function(wrap_pyfunction!(op_due_now, m)?)?;
    m.add_function(wrap_pyfunction!(op_account_audience, m)?)?;
    m.add_function(wrap_pyfunction!(op_account_custom, m)?)?;
    m.add_function(wrap_pyfunction!(op_account_days, m)?)?;
    m.add_function(wrap_pyfunction!(op_account_url, m)?)?;
    m.add_function(wrap_pyfunction!(op_child_discount, m)?)?;
    m.add_function(wrap_pyfunction!(op_usage_cost, m)?)?;
    m.add_function(wrap_pyfunction!(op_runway, m)?)?;
    m.add_function(wrap_pyfunction!(op_metered, m)?)?;
    m.add_function(wrap_pyfunction!(op_referral_config, m)?)?;
    m.add_function(wrap_pyfunction!(op_referral_cash, m)?)?;
    m.add_function(wrap_pyfunction!(op_referral_interval, m)?)?;
    m.add_function(wrap_pyfunction!(op_current_tier, m)?)?;
    m.add_function(wrap_pyfunction!(op_next_tier, m)?)?;
    m.add_function(wrap_pyfunction!(op_dice_wins, m)?)?;
    m.add_function(wrap_pyfunction!(op_hand_result, m)?)?;
    m.add_function(wrap_pyfunction!(op_mask_name, m)?)?;
    m.add_function(wrap_pyfunction!(op_mask_id, m)?)?;
    m.add_function(wrap_pyfunction!(op_ticket_waiting, m)?)?;
    m.add_function(wrap_pyfunction!(op_ticket_priority, m)?)?;
    m.add_function(wrap_pyfunction!(op_ticket_reopen, m)?)?;
    m.add_function(wrap_pyfunction!(op_canned, m)?)?;
    m.add_function(wrap_pyfunction!(op_broadcast_schedule, m)?)?;
    m.add_function(wrap_pyfunction!(op_broadcast_stop, m)?)?;
    m.add_function(wrap_pyfunction!(op_delivery_error, m)?)?;
    m.add_function(wrap_pyfunction!(op_broadcast_left, m)?)?;
    m.add_function(wrap_pyfunction!(op_phone, m)?)?;
    m.add_function(wrap_pyfunction!(op_phone_allowed, m)?)?;
    m.add_function(wrap_pyfunction!(op_card_digits, m)?)?;
    m.add_function(wrap_pyfunction!(op_card_valid, m)?)?;
    m.add_function(wrap_pyfunction!(op_card_mask, m)?)?;
    m.add_function(wrap_pyfunction!(op_phone_mask, m)?)?;
    m.add_function(wrap_pyfunction!(op_reseller_score, m)?)?;
    m.add_function(wrap_pyfunction!(op_member, m)?)?;
    m.add_function(wrap_pyfunction!(op_admin, m)?)?;
    m.add_function(wrap_pyfunction!(op_download_indices, m)?)?;
    Ok(())
}
