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
    let mut ids: Vec<i64> = sqlx::query_scalar(concat!(
        include_str!("eligible_prize.sql"),
        " ORDER BY s.id LIMIT 11"
    ))
    .bind(shop)
    .bind(id)
    .bind(spin)
    .bind(after)
    .fetch_all(&mut **tx)
    .await?;
    let more = ids.len() > 10;
    ids.truncate(10);
    Ok(json!({"ids":ids,"more":more}))
}

pub(super) async fn claim(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    user: i64,
    body: Bytes,
) -> Result<Value> {
    use pauru_server::queue;
    const UNAVAILABLE: Fail = Fail(409, "wheel_unavailable");
    #[derive(serde::Deserialize)]
    struct Claim {
        spin_id: i32,
        service_id: i32,
    }
    let Claim {
        spin_id,
        service_id,
    } = serde_json::from_slice(&body).map_err(|_| BAD)?;
    if spin_id <= 0 || service_id <= 0 {
        return Err(BAD);
    }
    let (kind,value):(String,i64)=sqlx::query_as("SELECT kind,value::bigint FROM wheel_spins WHERE shop_id=$1 AND customer_id=$2 AND id=$3 AND value>0 AND kind IN ('volume','days') FOR UPDATE")
        .bind(shop).bind(user).bind(spin_id).fetch_optional(&mut **tx).await?.ok_or(UNAVAILABLE)?;
    sqlx::query(concat!(
        include_str!("eligible_prize.sql"),
        " AND s.id=$5 FOR UPDATE OF s"
    ))
    .bind(shop)
    .bind(user)
    .bind(spin_id)
    .bind(0_i32)
    .bind(service_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(UNAVAILABLE)?;
    let (action, params) = if kind == "days" {
        (
            "extra_days",
            json!({"wheel_spin":spin_id,"extra_days":value}),
        )
    } else {
        (
            "extra_volume",
            json!({"wheel_spin":spin_id,"extra_gb":value}),
        )
    };
    let order:i64=sqlx::query_scalar("INSERT INTO orders(shop_id,customer_id,service_id,kind,params,status,source,amount,base_price,reseller_discount,code_discount,paid_at,created_at,updated_at)
        VALUES($1,$2,$3,$4,$5,'paid','wheel',0,0,0,0,now(),now(),now()) RETURNING id::bigint")
        .bind(shop).bind(user).bind(service_id).bind(action).bind(params).fetch_one(&mut **tx).await?;
    sqlx::query("UPDATE wheel_spins SET delivery=(coalesce(delivery::jsonb,'{}'::jsonb)||jsonb_build_object('order_id',$1::bigint))::json WHERE id=$2 AND shop_id=$3")
        .bind(order).bind(spin_id).bind(shop).execute(&mut **tx).await?;
    queue::enqueue(
        tx,
        queue::Job {
            shop: Some(shop),
            queue: "provision",
            kind: "order",
            payload: &json!({"order_id":order}),
            dedupe: Some(&format!("order:{order}:provision")),
            maximum: 8,
            delay_seconds: 0.,
        },
        None,
    )
    .await?
    .ok_or(DOWN)?;
    Ok(json!({"order_id":order}))
}
