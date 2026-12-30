use super::*;

#[derive(serde::Deserialize)]
struct Report {
    province: Option<String>,
    #[serde(default)]
    operators: Vec<String>,
    #[serde(default)]
    category: String,
    message: String,
}

pub(super) async fn dispute(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    service: i64,
    body: Bytes,
) -> Result<Value> {
    let report: Report = serde_json::from_slice(&body).map_err(|_| BAD)?;
    let names: Value =
        serde_json::from_str(include_str!("../../../../paurubot/i18n/fa.outages.json"))
            .map_err(|_| DOWN)?;
    if report.operators.len() > 10
        || report.category.chars().count() > 48
        || !(3..=2000).contains(&report.message.chars().count())
        || report.province.as_ref().is_some_and(|p| {
            !(0..31).any(|i| names[format!("outage_region_{i}")].as_str() == Some(p))
        })
    {
        return Err(BAD);
    }
    let mut operators = Vec::new();
    for op in report.operators {
        if !(0..10).any(|i| names[format!("outage_network_{i}")] == op) {
            return Err(BAD);
        }
        if !operators.contains(&op) {
            operators.push(op)
        }
    }
    let category = if report.category.is_empty() {
        "connection"
    } else {
        report.category.trim()
    };
    sqlx::query_scalar("INSERT INTO service_disputes(shop_id,customer_id,service_id,category,message,province,operators,status,staff_reply,created_at,updated_at)
 SELECT shop_id,customer_id,id,$4,$5,$6,$7,'open','',now(),now() FROM services
 WHERE shop_id=$1 AND customer_id=$2 AND id=$3 FOR SHARE
 RETURNING json_build_object('id',id,'status',status)")
 .bind(shop).bind(id).bind(service).bind(category).bind(report.message.trim()).bind(report.province).bind(json!(operators))
 .fetch_optional(&mut **tx).await?.ok_or(Fail(404,"service_not_found"))
}

#[derive(serde::Deserialize)]
struct Event {
    #[serde(default = "action_kind")]
    kind: String,
    #[serde(default)]
    action: String,
    #[serde(default)]
    screen: String,
    #[serde(default)]
    detail: serde_json::Map<String, Value>,
}
fn action_kind() -> String {
    "ui_action".into()
}

// json.dumps adds spaces after structural punctuation and escapes non-ASCII UTF-16 units.
fn detail_len(v: &Value) -> usize {
    match v {
        Value::Array(a) => {
            2 + a.len().saturating_sub(1) * 2 + a.iter().map(detail_len).sum::<usize>()
        }
        Value::Object(o) => {
            2 + o.len().saturating_sub(1) * 2
                + o.iter()
                    .map(|(k, v)| detail_len(&json!(k)) + 2 + detail_len(v))
                    .sum::<usize>()
        }
        _ => v
            .to_string()
            .encode_utf16()
            .map(|c| if c >= 127 { 6 } else { 1 })
            .sum(),
    }
}
pub(super) async fn telemetry(
    tx: &mut Transaction<'_, Postgres>,
    redis: &mut MultiplexedConnection,
    shop: i64,
    id: i64,
    body: Bytes,
) -> Result<Value> {
    let data: Event = serde_json::from_slice(&body).map_err(|_| BAD)?;
    if !matches!(data.kind.as_str(), "ui_action" | "client_error")
        || data.action.chars().count() > 96
        || data.screen.chars().count() > 64
    {
        return Err(BAD);
    }
    if webapp::hit(redis, &format!("rl:fx-telemetry:{shop}:{id}"), 60)
        .await
        .map_err(|_| DOWN)?
        > 120
    {
        return Err(Fail(429, "rate_limited"));
    }
    let detail = Value::Object(data.detail);
    if detail_len(&detail) > 2000 {
        return Err(Fail(422, "detail_too_large"));
    }
    sqlx::query("INSERT INTO client_telemetry_events(shop_id,customer_id,kind,action,screen,detail,created_at) VALUES($1,$2,$3,$4,$5,$6,now())")
 .bind(shop).bind(id).bind(data.kind).bind(data.action.trim()).bind(data.screen.trim()).bind(detail).execute(&mut **tx).await?;
    Ok(json!({"ok":true}))
}
#[test]
fn escaped_size() {
    assert_eq!(detail_len(&json!({"x":"آ😀"})), 27);
    assert_eq!(detail_len(&json!({"x":[1,2]})), 13);
}
