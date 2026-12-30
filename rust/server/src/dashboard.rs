//! Dashboard windows are half-open intervals anchored to transaction time in UTC.
use super::{
    App,
    sessions::{self, Action, Failure},
    timestamps,
};
use axum::{
    extract::{Query, State, rejection::QueryRejection},
    http::HeaderMap,
    response::Response,
};
use serde_json::{Value, json};
use sqlx::PgConnection;

#[derive(serde::Deserialize)]
pub struct Params {
    range: Option<String>,
    badges: Option<String>,
}

#[derive(Clone, Copy)]
pub struct Window {
    key: &'static str,
    slots: i32,
    seconds: i32,
}
impl Window {
    pub(crate) fn parse(key: Option<&str>) -> Self {
        let (key, slots, seconds) = match key {
            Some("24h") => ("24h", 24, 3600),
            Some("7d") => ("7d", 7, 86400),
            Some("90d") => ("90d", 90, 86400),
            _ => ("30d", 30, 86400),
        };
        Self {
            key,
            slots,
            seconds,
        }
    }
}
pub async fn get(
    State(app): State<App>,
    headers: HeaderMap,
    query: Result<Query<Params>, QueryRejection>,
) -> Response {
    let Ok(Query(params)) = query else {
        return sessions::invalid(&headers, &[]);
    };
    let badges = match params
        .badges
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("true" | "1" | "yes" | "on" | "y" | "t") => true,
        None | Some("false" | "0" | "no" | "off" | "n" | "f") => false,
        _ => return sessions::invalid(&headers, &["badges"]),
    };
    sessions::response(
        &app,
        &headers,
        Action::Dashboard(Window::parse(params.range.as_deref()), badges),
    )
    .await
}

fn percent(used: f64, total: f64) -> Option<f64> {
    (total > 0.).then(|| ((used / total).clamp(0., 1.) * 1000.).round() / 10.)
}
pub fn host() -> Value {
    let cpu = std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|line| {
            percent(
                line.split_whitespace().next()?.parse().ok()?,
                std::thread::available_parallelism().ok()?.get() as f64,
            )
        });
    let ram = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|info| {
            let read = |name: &str| {
                info.lines()
                    .find_map(|s| s.strip_prefix(name))?
                    .split_whitespace()
                    .next()?
                    .parse::<f64>()
                    .ok()
            };
            let total = read("MemTotal:")?;
            percent(total - read("MemAvailable:")?, total)
        });
    let disk = fs2::statvfs("/").ok().and_then(|v| {
        percent(
            v.total_space().saturating_sub(v.free_space()) as f64,
            v.total_space() as f64,
        )
    });
    json!({"cpu_percent":cpu,"ram_percent":ram,"disk_percent":disk})
}
pub async fn fetch(
    db: &mut PgConnection,
    shop: i64,
    profile: Option<i64>,
    grants: &[&str],
    window: Window,
    badges: bool,
) -> Result<Value, Failure> {
    if let Some(id) = profile {
        if badges {
            return Ok(json!({}));
        }
        let mut payload: Value = sqlx::query_scalar(include_str!("dashboard_reseller.sql"))
            .bind(shop)
            .bind(id)
            .fetch_optional(db)
            .await?
            .ok_or(Failure::Forbidden)?;
        timestamps::row(&mut payload["reseller"]);
        return Ok(payload);
    }
    let mut result = json!({});
    if !badges || grants.contains(&"payments.read") {
        result["pending_receipts"] = json!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM payments WHERE shop_id=$1 AND status='verifying'"
            )
            .bind(shop)
            .fetch_one(&mut *db)
            .await?
        );
    }
    if !badges || grants.contains(&"tickets.read") {
        result["open_tickets"] = json!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM tickets WHERE shop_id=$1 AND status='open'"
            )
            .bind(shop)
            .fetch_one(&mut *db)
            .await?
        );
    }
    if badges {
        return Ok(result);
    }
    let mut summary: Value = sqlx::query_scalar(include_str!("dashboard.sql"))
        .bind(shop)
        .bind(window.slots)
        .bind(window.seconds)
        .fetch_one(db)
        .await?;
    if let Some(panels) = summary["panels"].as_array_mut() {
        for panel in panels {
            timestamps::row(panel);
        }
    }
    summary["range"] = json!(window.key);
    for field in ["pending_receipts", "open_tickets"] {
        summary[field] = result[field].take();
    }
    Ok(summary)
}
