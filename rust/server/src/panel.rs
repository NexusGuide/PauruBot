//! Persist a normalized panel response under the caller's service lease and row lock.
pub mod monitor;
use serde_json::Value;
use sqlx::{Error, Postgres, Transaction};

pub struct Snapshot<'a> {
    pub used: i64,
    pub status: &'a str,
    /// None means the driver reports usage only. Zero bytes means unlimited.
    pub limits: Option<(i64, Option<&'a str>)>,
    pub online: Option<&'a str>,
    pub url: Option<&'a str>,
    pub data: &'a Value,
    /// Recognized client name and timestamp only. Never pass a raw user agent.
    pub client: Option<(&'a str, &'a str)>,
}
pub enum Change<'a> {
    Sync,
    Enable,
    Disable(&'a str),
}

pub async fn apply(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    s: Snapshot<'_>,
    change: Change<'_>,
) -> Result<bool, Error> {
    if s.used < 0 || s.limits.is_some_and(|(limit, _)| limit < 0) || !s.data.is_object() {
        return Err(Error::Protocol("invalid panel counters or metadata".into()));
    }
    let raw: Option<String> = sqlx::query_scalar(
        "SELECT value #>> '{}' FROM shop_settings WHERE shop_id=$1 AND key='usage_coefficient'",
    )
    .bind(shop)
    .fetch_optional(&mut **tx)
    .await?
    .flatten();
    let rate = raw
        .as_deref()
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(1.)
        .clamp(0.1, 10.);
    let used = if rate == 1. {
        s.used
    } else {
        let n = s.used as f64 * rate;
        if n >= i64::MAX as f64 {
            return Err(Error::Protocol("traffic counter overflow".into()));
        }
        n as i64
    };
    let reason = match change {
        Change::Disable(r) => Some(
            if r.is_empty() { "staff" } else { r }
                .chars()
                .take(32)
                .collect::<String>(),
        ),
        _ => None,
    };
    let status = match s.status {
        "disabled" | "on_hold" | "limited" | "expired" => s.status,
        _ => "active",
    };
    let (app, fetched) = s
        .client
        .map(|(app, at)| (Some(app.chars().take(48).collect::<String>()), Some(at)))
        .unwrap_or_default();
    let result = sqlx::query(include_str!("panel.sql"))
        .bind(shop)
        .bind(id)
        .bind(used)
        .bind(status)
        .bind(s.limits.map(|v| v.0))
        .bind(s.limits.and_then(|v| v.1))
        .bind(s.online)
        .bind(s.url.filter(|url| !url.is_empty()))
        .bind(s.data)
        .bind(app)
        .bind(fetched)
        .bind(matches!(change, Change::Sync))
        .bind(reason)
        .execute(&mut **tx)
        .await?;
    Ok(result.rows_affected() == 1)
}
