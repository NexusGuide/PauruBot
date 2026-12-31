use super::*;
use pauru_core::renewal;
const UNAVAILABLE: Fail = Fail(409, "renewal_preview_unavailable");

fn mode(row: &Value) -> &str {
    let valid = |v: &str| {
        matches!(
            v,
            "extend_reset" | "restart_reset" | "extend_carry" | "restart_carry"
        )
    };
    if let Some(m) = row["mode"].as_str().filter(|v| valid(v)) {
        return m;
    }
    if let Some(reset) = row["panel_reset"].as_bool() {
        return if reset {
            "extend_reset"
        } else {
            "extend_carry"
        };
    }
    if let Some(m) = row["cfg"]["renew_mode"].as_str().filter(|v| valid(v)) {
        return m;
    }
    if row["cfg"]["renew_resets_usage"] == false {
        "extend_carry"
    } else {
        "extend_reset"
    }
}
fn snapshot(expire: &Value, limit: i64, used: i64) -> Value {
    let mut snap = json!({"expire_at":expire,"data_limit":limit,"used_bytes":used,
        "remaining_bytes":(limit!=0).then(||limit.saturating_sub(used).max(0))});
    crate::timestamps::row(&mut snap);
    snap
}
pub(super) async fn read(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    user: i64,
    id: i64,
) -> Result<Value> {
    let row: Value = sqlx::query_scalar(include_str!("preview.sql"))
        .bind(shop)
        .bind(user)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(Fail(404, "order_not_found"))?;
    if row["expired"] == true {
        return Err(Fail(409, "order_expired"));
    }
    if row["kind"] != "renew" || crate::commerce::truthy(&row["national"]) {
        return Err(UNAVAILABLE);
    }
    if row["service"].is_null() || row["status"] == "deleted" {
        return Err(Fail(404, "service_not_found"));
    }
    if row["allowed"] != true {
        return Err(UNAVAILABLE);
    }
    if row["busy"] == true {
        return Err(Fail(409, "renewal_preview_busy"));
    }
    let (volume, due): (bool, Option<String>) =
        sqlx::query_as(include_str!("../management/renewal_schedule.sql"))
            .bind(id)
            .fetch_one(&mut **tx)
            .await?;
    let queued = volume || due.is_some();
    let lapsed = matches!(
        row["status"].as_str(),
        Some("expired" | "limited" | "disabled")
    );
    let policy = renewal::policy("renew", mode(&row), queued, lapsed, row["carry"] == true)
        .ok_or(UNAVAILABLE)?;
    let limit = row["quota"].as_i64().unwrap_or_default();
    let used = row["used"].as_i64().unwrap_or_default();
    let purchased = row["gb"]
        .as_i64()
        .unwrap_or_default()
        .max(0)
        .checked_mul(1 << 30)
        .ok_or(DOWN)?;
    let (target, reset) = renewal::volume(policy.1, policy.2, limit, used, purchased, false);
    let after = if queued {
        Value::Null
    } else {
        let expiry = if policy.0 == renewal::Rule::Append {
            &row["extended"]
        } else {
            &row["fresh"]
        };
        snapshot(
            expiry,
            i64::try_from(target.unwrap_or(limit.into())).map_err(|_| DOWN)?,
            if reset { 0 } else { used },
        )
    };
    let mut dates:Value=sqlx::query_scalar("SELECT json_build_object('created_at',now(),'expires_at',least(now()+interval '60 seconds',expires_at),'run_at',$2::text::timestamptz) FROM orders WHERE id=$1").bind(id).bind(&due).fetch_one(&mut **tx).await?;
    crate::timestamps::row(&mut dates);
    Ok(
        json!({"order_id":id,"service_id":row["service"],"plan_id":row["plan"],"amount":row["amount"],
        "computed_at":dates["created_at"],"valid_until":dates["expires_at"],"basis":"stored_service_snapshot",
        "timing":if volume{"volume"}else if queued{"queued"}else{"immediate"},"queued_until":dates["run_at"],
        "policy":{"time":policy.0.label(),"volume":policy.1.label(),"reset_usage":policy.2},
        "before":snapshot(&row["expiry"],limit,used),"after":after,"resets_usage":reset}),
    )
}
