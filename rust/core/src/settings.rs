//! Static shop policy shared by the dev server and the extension.
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

#[derive(Deserialize)]
pub struct Spec {
    pub key: String,
    pub kind: String,
    pub group: String,
    pub default: Value,
    pub secret: bool,
}
#[derive(Deserialize)]
pub struct Catalog {
    pub specs: Vec<Spec>,
    pub labels: Vec<String>,
    pub buttons: Vec<String>,
    pub menu: Value,
    pub foxima: Vec<String>,
    pub metadata: Value,
    layout: Value,
    alerts: Vec<String>,
    sections: Vec<String>,
    providers: Vec<String>,
}
pub static CATALOG: LazyLock<Catalog> = LazyLock::new(|| {
    serde_json::from_str(include_str!("settings.json")).expect("embedded shop settings")
});
pub fn spec(key: &str) -> Option<&'static Spec> {
    static INDEX: LazyLock<HashMap<&str, &Spec>> =
        LazyLock::new(|| CATALOG.specs.iter().map(|s| (s.key.as_str(), s)).collect());
    INDEX.get(key).copied()
}
pub fn account_layout(raw: &Value) -> Value {
    let mut seen = HashSet::new();
    let mut rows = vec![];
    for row in raw
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_array)
    {
        let mut buttons = vec![];
        for b in row {
            let Some(id) = b.as_str().or_else(|| b["id"].as_str()) else {
                continue;
            };
            if CATALOG.metadata["account_buttons"].get(id).is_none() || !seen.insert(id) {
                continue;
            }
            let style = b["style"]
                .as_str()
                .filter(|s| matches!(*s, "primary" | "success" | "danger"))
                .unwrap_or("none");
            buttons.push(json!({"id":id,"style":style}));
        }
        rows.extend(buttons.chunks(8).map(|r| json!(r)));
    }
    if rows.is_empty() {
        return CATALOG.layout.clone();
    }
    if !seen.contains("back") {
        rows.push(json!([{"id":"back","style":"none"}]))
    }
    Value::Array(rows)
}
pub fn boolean(text: &str) -> Option<bool> {
    match text.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "on" | "yes" => Some(true),
        "0" | "false" | "off" | "no" => Some(false),
        _ => None,
    }
}
pub fn validate_number(k: &str, n: i128) -> Result<(), String> {
    let (min, max, error) = match k {
        "ticket_open_limit" => (1, 50, "ticket_rule_invalid"),
        "ticket_body_max" => (100, 3500, "ticket_rule_invalid"),
        "ticket_message_limit" => (0, 100, "ticket_rule_invalid"),
        "ticket_reopen_days" => (0, 90, "ticket_rule_invalid"),
        "ticket_window_minutes" => (1, 1440, "ticket_rule_invalid"),
        "ticket_file_mb" => (1, 20, "ticket_rule_invalid"),
        "auto_renew_lead_hours" => (0, 72, "auto_renew_lead_invalid"),
        "wheel_dice_prize" | "wheel_games_prize" => (0, 1_000_000_000, "wheel_dice_prize_invalid"),
        "alerts_quiet_start" | "alerts_quiet_end" if !(0..=23).contains(&n) => {
            return Err(format!("{k} must be an hour from 0 to 23"));
        }
        "max_active_services" | "max_daily_purchases" if n < 0 => {
            return Err(format!("{k} must not be negative"));
        }
        "trial_hours" => (0, 720, "trial_hours must be between 0 and 720"),
        "trial_mb" => (0, 102400, "trial_mb must be between 0 and 102400"),
        "service_import_limit" => (0, 1000000, "import_limit_invalid"),
        "warn_remaining_gb" => (0, 10000, "warn_remaining_gb must be between 0 and 10000"),
        "ticket_reminder_minutes" => (
            0,
            10080,
            "ticket_reminder_minutes must be between 0 and 10080",
        ),
        "audit_retention_days" if n != 0 => (
            7,
            3650,
            "audit_retention_days must be 0 or between 7 and 3650",
        ),
        "on_hold_remind_hours" => (0, 720, "on_hold_remind_hours must be between 0 and 720"),
        "rebate_min_days" | "rebate_max_days" => (0, 36500, ""),
        "sale_gift_gb" => (0, 100000, ""),
        "sale_gift_valid" | "sale_gift_days" => (0, 3650, ""),
        "sale_gift_shop_cap" => (0, 1000000, ""),
        "sale_gift_cap" => (0, 10000, ""),
        "sale_gift_min" | "wheel_min_balance" => (0, 100000000000, ""),
        _ if k.starts_with("rebate_") && k.ends_with("_percent") => (0, 100, ""),
        _ if k.ends_with("_coupon_percent") => (0, 90, "event_coupon_invalid"),
        "pause_days" => (1, 90, ""),
        "pause_count" => (1, 10, ""),
        "pause_min_days" => (0, 30, ""),
        "emergency_gb" => (1, 20, ""),
        "emergency_hours" => (1, 72, ""),
        "emergency_cooldown" => (1, 365, ""),
        "emergency_minimum" => (0, 1000000000, ""),
        "emergency_daily" => (0, 1000000, ""),
        "emergency_price" => (0, 1000000000, ""),
        "emergency_ttl" => (1, 168, ""),
        "staff_self_quota" => (1, 30, ""),
        "ticket_live_seconds" => (0, 3600, ""),
        "credit_due_days" => (0, 90, ""),
        "delete_warn_days" => (0, 30, ""),
        "warn_time_percent" => (0, 99, ""),
        "test_cleanup_days" => (0, 3650, ""),
        "worker_update_concurrency" => (0, 1000, ""),
        "ticket_auto_close_days" => (0, 365, ""),
        "catalog_discount_draw_low" => (0, 1000000000, ""),
        "catalog_discount_draw_high" => (0, 1000000000, ""),
        "catalog_discount_draw_min_pct" => (0, 90, ""),
        "catalog_discount_draw_max_pct" => (0, 90, ""),
        "catalog_discount_draw_fixed_budget" => (0, 2000000000, ""),
        "catalog_discount_draw_percent_budget" => (0, 2000000000, ""),
        "catalog_discount_draw_minimum" => (0, 1000000000, ""),
        "catalog_discount_draw_quota" => (0, 100000, ""),
        "catalog_discount_percent" => (0, 90, ""),
        "wheel_service_panel" => (0, 2147483647, ""),
        "wheel_service_days" => (1, 3650, ""),
        "wheel_claim_hours" => (0, 8760, ""),
        "club_unit" => (0, 1000000000, ""),
        "short_first_hours" | "short_last_hours" => (0, 168, ""),
        _ => return Ok(()),
    };
    if (min..=max).contains(&n) {
        Ok(())
    } else if error.is_empty() {
        Err(format!("{k}_invalid"))
    } else {
        Err(error.to_owned())
    }
}

fn valid_filter(s: &str, path: bool) -> bool {
    if s.trim().is_empty() {
        return true;
    }
    let parts = s.split(',');
    parts.clone().count() <= 100
        && parts.map(str::trim).all(|p| {
            if p.len() > 128 {
                return false;
            }
            let valid = |segment: &str| {
                !matches!(segment, "" | "." | "..")
                    && segment.bytes().all(|c| {
                        c.is_ascii_alphanumeric()
                            || b"._-".contains(&c)
                            || c == if path { b'~' } else { b'@' }
                    })
            };
            if path {
                p.strip_prefix('/').is_some_and(|tail| {
                    tail.strip_suffix('/').unwrap_or(tail).split('/').all(valid)
                })
            } else {
                valid(p)
            }
        })
}
pub fn validate_text(k: &str, s: &str) -> Result<(), String> {
    let valid = match k {
        "start_effect" | "start_reaction" => {
            matches!(s, "" | "🔥" | "👍" | "👎" | "❤️" | "🎉" | "💩")
                || (k == "start_reaction" && matches!(s, "😍" | "👏" | "😁" | "🤩" | "💯" | "⚡"))
        }
        "qr_caption" => s.chars().count() <= 800,
        "qr_background_url" => {
            s.is_empty() || (s.trim().chars().count() <= 500 && s.trim().starts_with("https://"))
        }
        "wheel_style" => matches!(s, "wheel" | "dice" | "slot"),
        "terms_when" | "phone_when" => matches!(s, "entry" | "purchase"),
        "service_import_paths" | "service_import_owners"
            if !valid_filter(s, k == "service_import_paths") =>
        {
            return Err("import_filter_invalid".into());
        }
        _ => true,
    };
    if valid {
        Ok(())
    } else {
        Err(format!("{k}_invalid"))
    }
}
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
fn text(v: &Value, max: usize) -> bool {
    v.as_str()
        .is_some_and(|s| (1..=max).contains(&s.trim().chars().count()))
}
fn optional(v: &Value) -> &str {
    if truthy(v) {
        v.as_str().unwrap_or("?")
    } else {
        ""
    }
}
fn valid_faq(v: &Value) -> bool {
    let b = optional(&v["btn_text"]).trim();
    let u = optional(&v["btn_url"]).trim();
    text(&v["q"], 60)
        && text(&v["a"], 2000)
        && b.chars().count() <= 40
        && u.chars().count() <= 300
        && b.is_empty() == u.is_empty()
        && (u.is_empty() || u.starts_with("https://"))
}
fn valid_guide(v: &Value) -> bool {
    text(&v["title"], 40)
        && text(&v["text"], 3000)
        && ["media_url", "link"]
            .iter()
            .all(|k| !truthy(&v[k]) || optional(&v[k]).starts_with("https://"))
        && (v["media_type"].is_null()
            || matches!(
                v["media_type"].as_str(),
                Some("photo" | "video" | "animation" | "document" | "audio" | "")
            ))
}
fn valid_rules(items: &[Value]) -> bool {
    let mut seen = HashSet::new();
    let amount = |v: &Value| {
        if truthy(v) {
            v.as_u64().unwrap_or(u64::MAX)
        } else {
            0
        }
    };
    items.len() <= 20
        && items.iter().all(|v| {
            let Some(name) = v["provider"].as_str() else {
                return false;
            };
            let (low, high) = (amount(&v["min"]), amount(&v["max"]));
            CATALOG.providers.iter().any(|p| p == name)
                && seen.insert(name)
                && low <= 1_000_000_000_000
                && high <= 1_000_000_000_000
                && (high == 0 || low <= high)
                && (!truthy(&v["help"])
                    || v["help"]
                        .as_str()
                        .is_some_and(|s| s.chars().count() <= 2000))
        })
}
fn cron(v: &Value) -> Result<(), String> {
    let err = "cron_overrides_invalid";
    let map = v.as_object().filter(|o| o.len() <= 60).ok_or(err)?;
    for (name, cfg) in map {
        if !(1..=64).contains(&name.chars().count()) || !cfg.is_object() {
            return Err(err.into());
        }
        let enabled = cfg
            .get("enabled")
            .unwrap_or(&Value::Bool(true))
            .as_bool()
            .ok_or(err)?;
        if name == "worker.heartbeat" && !enabled {
            return Err("cron_protected".into());
        }
        if !cfg["interval_seconds"].is_null()
            && !matches!(cfg["interval_seconds"].as_i64(), Some(30..=604800))
        {
            return Err("cron_interval_invalid".into());
        }
    }
    Ok(())
}
pub fn validate_collection(k: &str, raw: &str) -> Result<(), String> {
    let v: Value = serde_json::from_str(raw).map_err(|_| format!("{k}_invalid"))?;
    if k == "cron_overrides" {
        return cron(&v);
    }
    let Some(a) = v.as_array() else { return Ok(()) };
    let int = |v: &Value| v.as_u64().or_else(|| v.as_bool().map(u64::from));
    let valid = match k {
        "pause_plans"
        | "emergency_plans"
        | "staff_self_plans"
        | "catalog_discount_draw_plans"
        | "trial_panel_ids"
        | "service_import_panel_ids" => a.iter().all(|x| x.as_u64().is_some_and(|n| n > 0)),
        "catalog_discount_category_ids" => {
            a.iter().all(|x| x.is_i64() || x.is_u64() || x.is_boolean())
        }
        "wallet_topup_presets" => {
            a.len() <= 8
                && a.iter()
                    .all(|x| matches!(x.as_u64(), Some(1..=10_000_000_000)))
        }
        "bulk_buy_tiers" => a.iter().all(|x| {
            matches!(int(&x["min"]), Some(2..=1000)) && matches!(int(&x["percent"]), Some(1..=90))
        }),
        "extra_packages" => {
            a.len() <= 12
                && a.iter().all(|x| {
                    matches!(x["unit"].as_str(), Some("gb" | "days"))
                        && matches!(int(&x["amount"]), Some(1..=100000))
                        && matches!(int(&x["price"]), Some(0..=10_000_000_000))
                })
        }
        "reject_reasons" => a.len() <= 12 && a.iter().all(|x| text(x, 120)),
        "auto_replies" => {
            a.len() <= 30
                && a.iter().all(|x| {
                    text(&x["text"], 2000)
                        && x["words"].as_array().is_some_and(|w| {
                            (1..=12).contains(&w.len()) && w.iter().all(|v| text(v, 40))
                        })
                })
        }
        "support_faq" => a.len() <= 20 && a.iter().all(valid_faq),
        "connection_guides" => a.len() <= 12 && a.iter().all(valid_guide),
        "payment_method_rules" => valid_rules(a),
        "alerts_muted" | "daily_report_sections" => {
            let allowed = if k == "alerts_muted" {
                &CATALOG.alerts
            } else {
                &CATALOG.sections
            };
            a.iter().all(|x| allowed.iter().any(|s| x == s))
        }
        _ => true,
    };
    if valid {
        Ok(())
    } else {
        Err(format!("{k}_invalid"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_is_unique_and_has_no_preconfigured_secrets() {
        let mut keys = HashSet::new();
        for s in &CATALOG.specs {
            assert!(keys.insert(&s.key));
            assert!(!s.secret || !truthy(&s.default));
            assert_eq!(spec(&s.key).unwrap().kind, s.kind);
        }
    }
    #[test]
    fn layout_deduplicates_and_preserves_safe_styles() {
        let raw = json!([[{"id":"back","style":"invalid"},"back","unknown"]]);
        assert_eq!(
            account_layout(&raw),
            json!([[{"id":"back","style":"none"}]])
        );
        assert_eq!(account_layout(&json!([])), CATALOG.layout);
    }
    #[test]
    fn heartbeat_and_payment_rules() {
        assert_eq!(
            validate_collection(
                "cron_overrides",
                r#"{"worker.heartbeat":{"enabled":false}}"#
            ),
            Err("cron_protected".into())
        );
        let p = &CATALOG.providers[0];
        for rules in [
            json!([{"provider":p},{"provider":p}]),
            json!([{"provider":p,"min":10,"max":9}]),
        ] {
            assert!(validate_collection("payment_method_rules", &rules.to_string()).is_err());
        }
    }
}
