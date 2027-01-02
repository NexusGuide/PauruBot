use super::*;

#[derive(serde::Deserialize)]
struct Lookup {
    panel_id: i64,
    username: String,
}

const MISSING: Fail = Fail(404, "external_user_not_found");

pub(super) fn counter(value: &Value) -> Result<i64> {
    match value {
        Value::Null => Ok(0),
        Value::String(s) if s.is_empty() => Ok(0),
        Value::String(s) => s.parse().map_err(|_| MISSING),
        _ => value.as_i64().ok_or(MISSING),
    }
}

pub(super) async fn lookup(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    body: Bytes,
) -> Result<Value> {
    let req: Lookup = serde_json::from_slice(&body).map_err(|_| BAD)?;
    let name = req.username.trim();
    if !(2..=120).contains(&name.chars().count()) {
        return Err(BAD);
    }
    let row=sqlx::query("SELECT kind,base_url,username,password_enc,options,tls_cert_pem,allow_private_address FROM panels WHERE id=$1 AND shop_id=$2 AND is_active").bind(req.panel_id).bind(shop).fetch_optional(&mut **tx).await?.ok_or(Fail(404,"panel_not_found"))?;
    let user = tokio::time::timeout(std::time::Duration::from_secs(17), async {
        crate::management::panel_access::connect(&row)
            .await?
            .user(name, None)
            .await
            .ok()
    })
    .await
    .ok()
    .flatten()
    .ok_or(MISSING)?;
    let raw = &user["expire"];
    let expiry = instant(tx, raw).await?;
    let mut public = json!({"panel_id":req.panel_id,"username":name,
    "status":user["status"].as_str().filter(|s|!s.is_empty()).unwrap_or("active"),
    "used_bytes":counter(&user["used_traffic"])?,"data_limit":counter(&user["data_limit"])?,"expire_at":expiry});
    crate::timestamps::row(&mut public);
    Ok(public)
}

pub(super) async fn instant(tx: &mut Transaction<'_, Postgres>, raw: &Value) -> Result<Value> {
    let seconds = raw
        .as_f64()
        .or_else(|| raw.as_str()?.trim().parse::<f64>().ok());
    let expiry: Value = if let Some(mut time) = seconds {
        if time > 1e11 {
            time /= 1000.
        }
        if time > 0. && time < 253402300800. {
            sqlx::query_scalar("SELECT to_jsonb(to_timestamp($1))")
                .bind(time)
                .fetch_one(&mut **tx)
                .await?
        } else {
            Value::Null
        }
    } else if let Some(iso) = raw.as_str().filter(|s| s.len() <= 64) {
        sqlx::query_scalar::<_,Option<Value>>("SELECT CASE WHEN $1::text ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}' AND pg_input_is_valid($1,'timestamptz') THEN to_jsonb($1::text::timestamptz) END").bind(iso).fetch_one(&mut **tx).await?.unwrap_or_default()
    } else {
        Value::Null
    };
    Ok(expiry)
}
