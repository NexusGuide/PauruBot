//! Child bot directory and scoped activity. SQL omits privileged audit/job
//! payloads for resellers before results leave Postgres.
use super::*;
use crate::tickets::LABEL;
use axum::{http::header, response::IntoResponse};

async fn directory(c: &mut Context<'_>) -> Result<Value> {
    let specs: Value = serde_json::from_str(include_str!(
        "../../../../paurubot/core/child_features_catalog.json"
    ))
    .map_err(|_| Failure::Unavailable)?;
    let keys = specs["features"]
        .as_array()
        .ok_or(Failure::Unavailable)?
        .iter()
        .filter_map(|s| s["key"].as_str())
        .collect::<Vec<_>>();
    let sql = include_str!("bots.sql").replace("{label}", LABEL);
    let items: Vec<Value> = sqlx::query_scalar(&sql)
        .bind(c.shop)
        .bind(keys)
        .fetch_all(&mut *c.db)
        .await?;
    Ok(timestamps::normalize(json!({"items":items})))
}

pub(super) async fn execute(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    if r.op == CustomerBots {
        return directory(c).await;
    }
    let staff = matches!(r.op, BotLogs | BotCsv);
    let category = r.query.get("category").map_or("all", String::as_str);
    let q = r.query.get("q").map_or("", String::as_str);
    let limit = r.number("limit", if r.csv() { 300 } else { 100 })?;
    if !(10..=300).contains(&limit)
        || q.chars().count() > 120
        || !matches!(
            category,
            "all" | "errors" | "orders" | "payments" | "jobs" | "audit"
        )
    {
        return Err(Failure::Invalid(vec![]));
    }
    let target = if staff {
        r.id.ok_or(Failure::NotFound)?
    } else {
        r.report_profile.ok_or(Failure::Forbidden)?
    };
    let bot:Value=sqlx::query_scalar("SELECT jsonb_build_object('shop_id',id,'title',title,'bot_username',bot_username,
 'kind',CASE WHEN own_account_id IS NOT NULL THEN 'own' ELSE 'reseller' END) FROM shops WHERE parent_id=$1
 AND CASE WHEN $3::bool THEN id=$2 AND (reseller_profile_id IS NOT NULL OR own_account_id IS NOT NULL OR own_owner_customer_id IS NOT NULL)
 ELSE reseller_profile_id=$2 END")
 .bind(c.shop).bind(target).bind(staff).fetch_optional(&mut *c.db).await?
 .ok_or(if staff{Failure::NotFound}else{Failure::Rule("reseller_bot_not_connected")})?;
    let id = bot["shop_id"].as_i64().ok_or(Failure::Unavailable)?;
    let sql = include_str!("bot_logs.sql").replace("{label}", LABEL);
    let rows: Vec<Value> = sqlx::query_scalar(&sql)
        .bind(id)
        .bind(limit.min(150))
        .bind(staff)
        .fetch_all(&mut *c.db)
        .await?;
    let needle = q.trim().to_lowercase();
    let mut counts = json!({"all":0,"errors":0,"orders":0,"payments":0,"jobs":0,"audit":0});
    let mut items = Vec::new();
    for mut row in rows {
        if !needle.is_empty()
            && !["title", "status", "actor", "detail", "error", "category"]
                .map(|k| row[k].as_str().unwrap_or_default())
                .join(" ")
                .to_lowercase()
                .contains(&needle)
        {
            continue;
        }
        let kind = row["category"].as_str().ok_or(Failure::Unavailable)?;
        let error = row["level"] == "error";
        for key in ["all", kind, "errors"] {
            if key != "errors" || error {
                counts[key] = json!(counts[key].as_i64().unwrap_or_default() + 1)
            }
        }
        if items.len() < limit as usize
            && (category == "all" || category == kind || (category == "errors" && error))
        {
            timestamps::row(&mut row);
            items.push(row)
        }
    }
    Ok(json!({"bot":bot,"items":items,"counts":counts}))
}

pub(crate) fn download(data: Value, mine: bool) -> Response {
    const COLUMNS: [&str; 9] = [
        "at", "category", "level", "title", "status", "actor", "detail", "amount", "error",
    ];
    let mut csv = format!("\u{feff}{}\r\n", COLUMNS.join(","));
    for row in data["items"].as_array().into_iter().flatten() {
        for (i, key) in COLUMNS.iter().enumerate() {
            if i > 0 {
                csv.push(',')
            }
            if *key == "amount" && row[*key].is_number() {
                csv.push_str(&row[*key].to_string())
            } else {
                crate::admin::csv_field(&mut csv, &row[*key])
            }
        }
        csv.push_str("\r\n");
    }
    let name = format!(
        "attachment; filename=\"{}bot-{}-logs.csv\"",
        if mine { "my-" } else { "" },
        data["bot"]["shop_id"]
    );
    (
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (header::CONTENT_DISPOSITION, name),
            (header::CACHE_CONTROL, "no-store".to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        csv,
    )
        .into_response()
}
