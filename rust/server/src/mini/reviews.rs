use super::*;
const DENIED: Fail = Fail(403, "forbidden");
pub(super) async fn authorize(tx: &mut Transaction<'_, Postgres>, who: &Identity) -> Result<i64> {
    let (staff,role):(i64,String) = sqlx::query_as(
        "SELECT id::bigint,role FROM staff WHERE shop_id=$1 AND telegram_id=$2 AND is_active FOR SHARE",
    )
    .bind(who.shop)
    .bind(who.user.id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(DENIED)?;
    if role == "reseller" || !pauru_core::access::allows(&role, "payments.review", None) {
        return Err(DENIED);
    }
    Ok(staff)
}
fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
pub(super) async fn list(tx: &mut Transaction<'_, Postgres>, shop: i64) -> Result<Value> {
    let candidates:Vec<(Value,String,Value,bool)>=sqlx::query_as(
 "SELECT json_build_object('id',p.id,'provider',p.provider,'amount',p.amount,
 'customer',CASE WHEN nullif(c.username,'') IS NOT NULL THEN '@'||c.username ELSE coalesce(nullif(c.first_name,''),c.telegram_id::text) END,
 'customer_id',p.customer_id,'created_at',p.created_at,'has_receipt',coalesce(p.receipt_file_id<>'',false),
 'receipt_text',p.receipt_text,'duplicate_of_id',p.duplicate_of_id),p.status,
 json_build_object('late',p.meta->'late_tx','disputed',p.meta->'disputed_tx','amount',p.meta->'disputed_amount'),
 coalesce(p.failure_reason='rial_order_mismatch',false)
 FROM payments p JOIN customers c ON c.shop_id=p.shop_id AND c.id=p.customer_id
 WHERE p.shop_id=$1 AND ((p.status='verifying' AND (p.provider='card' OR p.meta->>'late_tx' IS NOT NULL))
 OR (p.status='disputed' AND (p.meta->>'disputed_tx' IS NOT NULL OR p.failure_reason='rial_order_mismatch')))
 ORDER BY p.id LIMIT 60").bind(shop).fetch_all(&mut **tx).await?;
    let mut items = Vec::new();
    for (mut row, status, meta, mismatch) in candidates {
        let amount = meta["amount"]
            .as_i64()
            .or_else(|| meta["amount"].as_str()?.parse().ok())
            .filter(|_| truth(&meta["disputed"]));
        let decision = pauru_core::payments::review(
            &status,
            row["provider"].as_str().ok_or(DOWN)?,
            truth(&meta["late"]),
            amount,
            mismatch,
            false,
        );
        if decision.awaiting {
            row["review_amount"] = json!(decision.credit);
            crate::timestamps::row(&mut row);
            items.push(row);
            if items.len() == 20 {
                break;
            }
        }
    }
    Ok(json!({"items":items}))
}
pub(super) async fn file(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    payment: i64,
) -> Result<String> {
    let file: Option<String> =
        sqlx::query_scalar("SELECT receipt_file_id FROM payments WHERE shop_id=$1 AND id=$2")
            .bind(shop)
            .bind(payment)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(Fail(404, "not_found"))?;
    file.filter(|s| !s.is_empty())
        .ok_or(Fail(404, "no_receipt"))
}

pub(super) async fn dashboard(tx: &mut Transaction<'_, Postgres>, who: &Identity) -> Result<Value> {
    let (role,profile,permissions):(String,Option<i64>,Option<Value>)=sqlx::query_as(
 "SELECT f.role,r.id::bigint,r.permissions FROM staff f LEFT JOIN reseller_profiles r
 ON r.shop_id=f.shop_id AND r.id=f.reseller_profile_id AND r.is_active AND (r.expires_at IS NULL OR r.expires_at>now())
 WHERE f.shop_id=$1 AND f.telegram_id=$2 AND f.is_active FOR SHARE OF f")
.bind(who.shop).bind(who.user.id).fetch_optional(&mut **tx).await?.ok_or(DENIED)?;
    let (profile, rights) = if role == "reseller" {
        let allow: Vec<String> =
            serde_json::from_value(permissions.ok_or(DENIED)?).map_err(|_| DENIED)?;
        (Some(profile.ok_or(DENIED)?), Some(allow))
    } else {
        (None, None)
    };
    let grants = pauru_core::access::grants(&role, rights.as_deref());
    if !grants.contains(&"dashboard.view") {
        return Err(DENIED);
    }
    let mut data = crate::dashboard::fetch(
        tx,
        who.shop,
        profile,
        &grants,
        crate::dashboard::Window::parse(None),
        false,
    )
    .await
    .map_err(|e| match e {
        crate::sessions::Failure::Forbidden => DENIED,
        _ => DOWN,
    })?;
    data.as_object_mut().ok_or(DOWN)?.remove("series");
    if profile.is_none() {
        data["host"] = tokio::task::spawn_blocking(crate::dashboard::host)
            .await
            .map_err(|_| DOWN)?;
    }
    Ok(data)
}
