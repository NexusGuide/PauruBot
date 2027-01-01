use super::*;
const GATEWAY: Fail = Fail(502, "atlaspay_custom_unavailable");
const MISSING: Fail = Fail(404, "payment_not_found");
#[derive(serde::Deserialize)]
struct Receipt {
    external_id: String,
    #[serde(default)]
    tracking_code: String,
    #[serde(default)]
    receipt_url: String,
}
fn valid_id(id: &str) -> bool {
    (2..=120).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}
async fn post(key: &str, path: &str, data: Value) -> Result<Value> {
    let url = format!("https://api.atlaspay.ir/v1/custom/orders{path}");
    #[cfg(debug_assertions)]
    let url = if key == "test-only-atlas" && env::var("ENVIRONMENT").as_deref() == Ok("test") {
        let port = env::var("PAURU_TEST_ATLAS_PORT")
            .map_err(|_| DOWN)?
            .parse::<u16>()
            .map_err(|_| DOWN)?;
        format!("http://127.0.0.1:{port}/v1/custom/orders{path}")
    } else {
        url
    };
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| DOWN)?;
    let mut response = client
        .post(url)
        .bearer_auth(key)
        .header("Accept", "application/json")
        .json(&data)
        .send()
        .await
        .map_err(|_| GATEWAY)?;
    if !response.status().is_success() {
        return Err(GATEWAY);
    }
    let mut raw = Zeroizing::new(Vec::new());
    while let Some(chunk) = response.chunk().await.map_err(|_| GATEWAY)? {
        if raw.len() + chunk.len() > 524288 {
            return Err(GATEWAY);
        }
        raw.extend_from_slice(&chunk);
    }
    let mut value: Value = serde_json::from_slice(&raw).map_err(|_| GATEWAY)?;
    if !value.is_object() {
        return Err(GATEWAY);
    }
    for k in ["data", "Data"] {
        if let Some(inner) = value[k].as_object().cloned() {
            value.as_object_mut().ok_or(GATEWAY)?.extend(inner);
            break;
        }
    }
    Ok(value)
}
pub(super) async fn execute(
    tx: &mut Transaction<'_, Postgres>,
    who: &Identity,
    user: i64,
    op: Op,
    body: Bytes,
) -> Result<Value> {
    let shop = who.shop;
    let cfg=sqlx::query_scalar::<_,Value>("SELECT coalesce(jsonb_object_agg(key,value),'{}') FROM shop_settings WHERE shop_id=$1 AND key IN ('atlaspay_payment_mode','atlaspay_api_key')").bind(shop).fetch_one(&mut **tx).await?;
    if cfg["atlaspay_payment_mode"] != "custom" {
        return Err(Fail(403, "atlaspay_custom_disabled"));
    }
    let key = Zeroizing::new(
        crate::management::stock::secret_cipher(b"payment")
            .map_err(|_| DOWN)?
            .decrypt(cfg["atlaspay_api_key"]["enc"].as_str().ok_or(GATEWAY)?)
            .map_err(|_| GATEWAY)?,
    );
    let key = std::str::from_utf8(&key).map_err(|_| GATEWAY)?.trim();
    if key.is_empty() {
        return Err(GATEWAY);
    }
    if op == Op::AtlasReceipt {
        let r: Receipt = serde_json::from_slice(&body).map_err(|_| BAD)?;
        if !valid_id(&r.external_id)
            || r.tracking_code.chars().count() > 120
            || r.receipt_url.chars().count() > 500
        {
            return Err(BAD);
        }
        let owned=sqlx::query_scalar::<_,i64>("SELECT id::bigint FROM payments WHERE shop_id=$1 AND customer_id=$2 AND status='pending' AND
 (meta->>'atlaspay_custom_id'=$3 OR (provider='atlaspay' AND provider_ref=$3)) FOR SHARE").bind(shop).bind(user).bind(&r.external_id).fetch_optional(&mut **tx).await?;
        if owned.is_none() {
            return Err(MISSING);
        }
        return post(
            key,
            &format!("/{}/receipt", r.external_id),
            json!({"tracking_code":r.tracking_code,"receipt_url":r.receipt_url}),
        )
        .await;
    }
    let id = serde_json::from_slice::<Value>(&body).map_err(|_| BAD)?["payment_id"]
        .as_i64()
        .ok_or(BAD)?;
    let (amount,status,previous)=sqlx::query_as::<_,(i64,String,Option<Value>)>("SELECT amount::bigint,status,meta->'atlaspay_custom_order' FROM payments WHERE shop_id=$1 AND customer_id=$2 AND id=$3 AND provider='atlaspay' FOR UPDATE").bind(shop).bind(user).bind(id).fetch_optional(&mut **tx).await?.ok_or(MISSING)?;
    if status != "pending" {
        return Err(Fail(409, "payment_not_pending"));
    }
    if let Some(previous) = previous {
        return Ok(json!({"payment_id":id,"order":previous}));
    }
    let order=post(key,"",json!({"order_id":id.to_string(),"amount":amount.checked_mul(10).ok_or(BAD)?,"customer_ref":who.user.id.to_string(),"callback_url":""})).await?;
    let reference = ["external_id", "id", "order_id"]
        .iter()
        .find_map(|k| match &order[*k] {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .filter(|s| valid_id(s))
        .ok_or(GATEWAY)?;
    sqlx::query("UPDATE payments SET meta=(coalesce(meta::jsonb,'{}')||jsonb_build_object('atlaspay_custom_id',$1::text,'atlaspay_custom_order',$2::jsonb)),updated_at=now() WHERE id=$3 AND shop_id=$4 AND customer_id=$5").bind(reference).bind(&order).bind(id).bind(shop).bind(user).execute(&mut **tx).await?;
    Ok(json!({"payment_id":id,"order":order}))
}
