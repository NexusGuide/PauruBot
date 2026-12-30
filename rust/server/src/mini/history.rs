use super::*;

pub(super) async fn series(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    service: i64,
    q: &HashMap<String, String>,
) -> Result<Value> {
    let days = q
        .get("days")
        .map(|d| d.parse::<i32>())
        .transpose()
        .map_err(|_| BAD)?
        .unwrap_or(7);
    if !matches!(days, 7 | 30) {
        return Err(Fail(422, "unsupported_usage_window"));
    }
    let mut result: Value = sqlx::query_scalar(
        "WITH samples AS (
 SELECT observed_at,used_bytes,break_before,period_key FROM service_usage
 WHERE service_id=$3 AND observed_at BETWEEN now()-make_interval(days=>$4) AND now()
 ORDER BY observed_at LIMIT ($4*24+1)
 ), points AS (
 SELECT observed_at,used_bytes,break_before OR coalesce(
 period_key<>lag(period_key) OVER w OR used_bytes<lag(used_bytes) OVER w OR
 observed_at-lag(observed_at) OVER w>interval '2 hours',false) AS boundary
 FROM samples WINDOW w AS (ORDER BY observed_at))
 SELECT json_build_object('service_id',s.id,'days',$4,'resolution','hourly_last_observation',
 'from',now()-make_interval(days=>$4),'to',now(),
 'points',coalesce((SELECT json_agg(json_build_object('at',observed_at,'used_bytes',used_bytes,
 'break_before',boundary) ORDER BY observed_at) FROM points),'[]'::json),
 'last_observed_at',(SELECT max(observed_at) FROM points))
 FROM services s WHERE s.shop_id=$1 AND s.customer_id=$2 AND s.id=$3 AND s.status<>'deleted'",
    )
    .bind(shop)
    .bind(id)
    .bind(service)
    .bind(days)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(Fail(404, "service_not_found"))?;
    if let Some(points) = result["points"].as_array_mut() {
        points.iter_mut().for_each(crate::timestamps::row);
    }
    for key in ["from", "to", "last_observed_at"] {
        let mut value = json!({"at":result[key].take()});
        crate::timestamps::row(&mut value);
        result[key] = value["at"].take();
    }
    Ok(result)
}

pub(super) async fn policy(tx: &mut Transaction<'_, Postgres>, shop: i64) -> Result<Value> {
    let (currency,cfg,allowed):(String,Value,bool)=sqlx::query_as("SELECT currency,
 (SELECT coalesce(jsonb_object_agg(key,value),'{}'::jsonb) FROM shop_settings WHERE shop_id=s.id AND key IN ('wallet_transfer_enabled','wallet_transfer_min','wallet_transfer_daily_max')),
 parent_id IS NULL OR coalesce(
 (SELECT (value->>'wallet_transfer')::boolean FROM shop_settings WHERE shop_id=s.id AND key='child_bot_features' AND jsonb_typeof(value::jsonb->'wallet_transfer')='boolean'),
 (SELECT (value->>'wallet_transfer')::boolean FROM shop_settings WHERE shop_id=s.parent_id AND key='child_bot_default_features' AND jsonb_typeof(value::jsonb->'wallet_transfer')='boolean'),false)
 FROM shops s WHERE s.id=$1").bind(shop).fetch_one(&mut **tx).await?;
    Ok(
        json!({"currency":currency,"enabled":allowed && cfg["wallet_transfer_enabled"]==true,
 "minimum":cfg["wallet_transfer_min"].as_i64().unwrap_or(10000).max(1),
 "maximum":100000000,"daily_maximum":cfg["wallet_transfer_daily_max"].as_i64().unwrap_or(5000000)}),
    )
}

pub(super) async fn targets(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    q: &HashMap<String, String>,
) -> Result<Value> {
    let spin = q
        .get("spin_id")
        .and_then(|n| n.parse::<i32>().ok())
        .filter(|n| *n > 0)
        .ok_or(BAD)?;
    let after = q
        .get("after")
        .map(|n| n.parse::<i32>())
        .transpose()
        .map_err(|_| BAD)?
        .unwrap_or(0);
    if after < 0 {
        return Err(BAD);
    }
    let mut ids:Vec<i64>=sqlx::query_scalar("SELECT s.id::bigint FROM wheel_spins w
 JOIN services s ON s.shop_id=w.shop_id AND s.customer_id=w.customer_id
 JOIN panels p ON p.id=s.panel_id AND p.shop_id=s.shop_id
 WHERE w.shop_id=$1 AND w.customer_id=$2 AND w.id=$3 AND s.id>$4
 AND coalesce(w.delivery->>'order_id','') IN ('','0','false')
 AND (coalesce(w.delivery->>'deadline','') IN ('','0') OR
 CASE WHEN (w.delivery->>'deadline') ~ '^[0-9]+$' THEN (w.delivery->>'deadline')::numeric>floor(extract(epoch from now())) ELSE false END)
 AND s.status='active' AND NOT s.is_trial AND coalesce(s.disabled_reason,'')=''
 AND coalesce(s.pause_state->>'until','') IN ('','0','false') AND p.is_active AND NOT p.national_mode
 AND p.kind NOT IN ('mikrotik','ibsng') AND (s.expire_at IS NULL OR s.expire_at>now())
 AND ((w.kind='days' AND s.expire_at IS NOT NULL) OR (w.kind='volume' AND s.data_limit<>0))
 ORDER BY s.id LIMIT 11").bind(shop).bind(id).bind(spin).bind(after).fetch_all(&mut **tx).await?;
    let more = ids.len() > 10;
    ids.truncate(10);
    Ok(json!({"ids":ids,"more":more}))
}
