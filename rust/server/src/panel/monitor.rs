//! Persist a completed probe and enqueue transitions in the same SQL transaction.
use crate::queue::{self, Job};
use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
use std::collections::BTreeMap;

pub enum Probe<'a> {
    Success { stats: &'a Value, latency_ms: i32 },
    Failure(&'a str),
}

fn nodes(stats: &Value) -> BTreeMap<String, (String, bool)> {
    stats["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|n| n.is_object())
        .map(|n| {
            let id = n["id"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| n["id"].to_string());
            let name = n["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(&id)
                .to_owned();
            let healthy = matches!(
                n["status"]
                    .as_str()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .as_str(),
                "connected" | "healthy" | "online"
            );
            (id, (name, healthy))
        })
        .collect()
}
fn quota(stats: &Value) -> Option<i64> {
    let a = &stats["admin"];
    [("users", "max_users"), ("used_traffic", "data_limit")]
        .into_iter()
        .filter_map(|(used, limit)| {
            let total = a[limit].as_f64().filter(|v| *v > 0.)?;
            let fraction = a[used].as_f64()? / total;
            (fraction >= 0.9).then_some((fraction * 100.) as i64)
        })
        .max()
}

pub async fn record(
    tx: &mut Transaction<'_, Postgres>,
    cache: &redis::Client,
    shop: i64,
    panel: i64,
    probe: Probe<'_>,
) -> Result<Vec<Value>, Box<dyn std::error::Error + Send + Sync>> {
    let Some((previous,minutes))=sqlx::query_as::<_,(Value,Option<i64>)>("SELECT stats,
      CASE WHEN down_since IS NOT NULL THEN greatest(1,floor(extract(epoch FROM (clock_timestamp()-down_since))/60)::bigint) END
      FROM panels WHERE id=$1 AND shop_id=$2 AND NOT national_mode FOR UPDATE")
      .bind(panel).bind(shop).fetch_optional(&mut **tx).await? else{return Ok(vec![])};
    let (stats, latency, error) = match probe {
        Probe::Success { stats, latency_ms } if stats.is_object() && latency_ms >= 0 => {
            (Some(stats), Some(latency_ms), None)
        }
        Probe::Success { .. } => return Err("invalid panel probe".into()),
        Probe::Failure(reason) => (
            None,
            None,
            Some(reason.chars().take(255).collect::<String>()),
        ),
    };
    sqlx::query("INSERT INTO panel_checks(panel_id,checked_at,ok,latency_ms,error) VALUES($1,clock_timestamp(),$2,$3,$4)")
        .bind(panel).bind(stats.is_some()).bind(latency).bind(&error).execute(&mut **tx).await?;
    let mut alerts = vec![];
    if let Some(stats) = stats {
        sqlx::query("UPDATE panels SET stats=$2,stats_at=statement_timestamp(),health_checked_at=statement_timestamp(),updated_at=statement_timestamp(),is_healthy=true,health_error=NULL,down_since=NULL WHERE id=$1")
        .bind(panel).bind(stats).execute(&mut **tx).await?;
        if let Some(minutes) = minutes {
            alerts.push(json!({"event":"up","minutes":minutes}));
        }
        let before = nodes(&previous);
        for (id, (name, ok)) in nodes(stats) {
            if before.get(&id).is_some_and(|(_, was)| *was != ok) {
                alerts.push(json!({"event":if ok{"node_up"}else{"node_down"},"node":name}));
            }
        }
        if let Some(percent) = quota(stats) {
            let mut conn = cache.get_multiplexed_async_connection().await?;
            let first = redis::cmd("SET")
                .arg(format!("once:panel:{panel}:quota"))
                .arg(1)
                .arg("NX")
                .arg("EX")
                .arg(86400)
                .query_async::<Option<String>>(&mut conn)
                .await?;
            if first.is_some() {
                alerts.push(json!({"event":"quota","percent":percent}));
            }
        }
    } else {
        let down = minutes.is_none()
            && sqlx::query_scalar::<_, bool>(
                "SELECT count(*)=2 AND count(*) FILTER(WHERE ok)=0 FROM
        (SELECT ok FROM panel_checks WHERE panel_id=$1 ORDER BY checked_at DESC,id DESC LIMIT 2) q",
            )
            .bind(panel)
            .fetch_one(&mut **tx)
            .await?;
        sqlx::query("UPDATE panels SET health_checked_at=statement_timestamp(),updated_at=statement_timestamp(),health_error=$2,
         down_since=CASE WHEN $3 THEN statement_timestamp() ELSE down_since END,
         is_healthy=CASE WHEN $3 THEN false ELSE is_healthy END WHERE id=$1")
        .bind(panel).bind(&error).bind(down).execute(&mut **tx).await?;
        if down {
            alerts.push(json!({"event":"down","error":error}));
        }
    }
    for payload in &mut alerts {
        payload["panel_id"] = json!(panel);
        queue::enqueue(
            tx,
            Job {
                shop: Some(shop),
                queue: "notify",
                kind: "panel_alert",
                payload,
                dedupe: None,
                maximum: 8,
                delay_seconds: 0.,
            },
            None,
        )
        .await?;
    }
    Ok(alerts)
}
