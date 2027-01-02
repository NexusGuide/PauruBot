use super::*;
use pauru_server::{
    panel::{self, Change, Snapshot},
    token_api::Error,
};
use sha2::{Digest, Sha256};
use sqlx::Row;

async fn observe(tx: &mut Transaction<'_, Postgres>, shop: i64, id: i64, used: i64) -> Result<()> {
    let mut row:Value=sqlx::query_scalar("SELECT jsonb_build_object('panel',panel_id,'name',panel_username,'limit',data_limit,'expire_at',expire_at) FROM services WHERE shop_id=$1 AND id=$2 FOR UPDATE").bind(shop).bind(id).fetch_one(&mut **tx).await?;
    crate::timestamps::row(&mut row);
    let mut key = String::new();
    receipts::dump(
        &json!([row["panel"], row["name"], row["limit"], row["expire_at"]]),
        &mut key,
    );
    let hash = format!("{:x}", Sha256::digest(key));
    sqlx::query("WITH stamp AS MATERIALIZED (SELECT clock_timestamp() at_time),
        prev AS (SELECT * FROM service_usage WHERE service_id=$1 ORDER BY observed_at DESC LIMIT 1)
        INSERT INTO service_usage(service_id,bucket_at,observed_at,used_bytes,period_key,break_before,source)
        SELECT $1,date_trunc('hour',at_time,'UTC'),at_time,$2,$3,coalesce(period_key<>$3 OR used_bytes>$2 OR
        at_time-observed_at>interval '2 hours' OR (break_before AND bucket_at=date_trunc('hour',at_time,'UTC')),false),'poll'
        FROM stamp LEFT JOIN prev ON true WHERE observed_at IS NULL OR observed_at<at_time
        ON CONFLICT(service_id,bucket_at) DO UPDATE SET observed_at=excluded.observed_at,used_bytes=excluded.used_bytes,
        period_key=excluded.period_key,break_before=excluded.break_before,source=excluded.source
        WHERE service_usage.observed_at<excluded.observed_at").bind(id).bind(used).bind(hash).execute(&mut **tx).await?;
    Ok(())
}

async fn refresh(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    customer: i64,
    id: i64,
    revoke: bool,
) -> Result<()> {
    let row=sqlx::query("SELECT p.kind,p.base_url,p.username,p.password_enc,p.options,p.tls_cert_pem,p.allow_private_address,p.national_mode,s.panel_username
        FROM services s JOIN panels p ON p.id=s.panel_id WHERE s.shop_id=$1 AND s.customer_id=$2 AND s.id=$3 AND s.status<>'deleted' FOR UPDATE OF s")
        .bind(shop).bind(customer).bind(id).fetch_optional(&mut **tx).await?.ok_or(MISSING)?;
    let unavailable = || {
        if revoke {
            Err(Fail(502, "panel_error"))
        } else {
            Ok(())
        }
    };
    if row.try_get::<bool, _>("national_mode")? {
        return unavailable();
    }
    let name: &str = row.try_get("panel_username")?;
    let Some(driver) = crate::management::panel_access::connect(&row).await else {
        return unavailable();
    };
    let response = if revoke {
        driver.revoke(name).await
    } else {
        driver.user(name, None).await
    };
    let raw = match response {
        Ok(user) => user,
        Err(Error::Http(404)) if !revoke => {
            sqlx::query("UPDATE services SET status='deleted',deleted_at=now(),delete_reason='missing on panel',updated_at=now() WHERE id=$1 AND shop_id=$2 AND customer_id=$3").bind(id).bind(shop).bind(customer).execute(&mut **tx).await?;
            return unavailable();
        }
        Err(_) => return unavailable(),
    };
    let (Ok(used), Ok(limit)) = (
        external::counter(&raw["used_traffic"]),
        external::counter(&raw["data_limit"]),
    ) else {
        return unavailable();
    };
    if used < 0 || limit < 0 {
        return unavailable();
    }
    let expiry = external::instant(tx, &raw["expire"]).await?;
    let online = external::instant(tx, &raw["online_at"]).await?;
    let fetched = external::instant(tx, &raw["sub_updated_at"]).await?;
    let app = raw["sub_last_user_agent"]
        .as_str()
        .and_then(pauru_core::client_app::client_app);
    let base: &str = row.try_get("base_url")?;
    let url = raw["subscription_url"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|s| {
            if s.starts_with("https://") || s.starts_with("http://") {
                s.to_owned()
            } else {
                format!(
                    "{}/{}",
                    base.trim_end_matches('/'),
                    s.trim_start_matches('/')
                )
            }
        });
    let data = if raw["id"].is_number() || raw["id"].is_string() {
        json!({"id":raw["id"]})
    } else {
        json!({})
    };
    panel::apply(
        tx,
        shop,
        id,
        Snapshot {
            used,
            status: raw["status"].as_str().unwrap_or("active"),
            limits: Some((limit, expiry.as_str())),
            online: online.as_str(),
            url: url.as_deref(),
            data: &data,
            client: app.as_deref().zip(fetched.as_str()),
        },
        Change::Sync,
    )
    .await?;
    if !revoke
        && used < 1_i64 << 53
        && (raw["used_traffic"].is_i64()
            || raw["used_traffic"].as_str().is_some_and(|s| {
                s.len() <= 16 && !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
            }))
    {
        observe(tx, shop, id, used).await?;
    }
    Ok(())
}

pub(in crate::mini) async fn detail(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    customer: i64,
    id: i64,
    query: &HashMap<String, String>,
) -> Result<Value> {
    let refresh_requested = match query
        .get("refresh")
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        None | Some("false" | "no" | "n" | "f" | "off" | "0") => false,
        Some("true" | "yes" | "y" | "t" | "on" | "1") => true,
        _ => return Err(BAD),
    };
    if refresh_requested {
        refresh(tx, shop, customer, id, false).await?
    }
    let row = sqlx::query_scalar(&format!(
        "{SELECT} AND s.id=$3 AND ($4 OR s.status<>'deleted')"
    ))
    .bind(shop)
    .bind(customer)
    .bind(id)
    .bind(refresh_requested)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(MISSING)?;
    Ok(json!({"service":Settings::load(tx,shop).await?.view(row)}))
}

pub(in crate::mini) async fn revoke(
    mut tx: Transaction<'_, Postgres>,
    redis: &mut MultiplexedConnection,
    shop: i64,
    customer: i64,
    id: i64,
) -> Result<Value> {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use std::time::Duration;
    const BUSY: Fail = Fail(409, "service_busy");
    sqlx::query("SELECT id FROM services WHERE id=$1 AND customer_id=$2 AND shop_id=$3 AND status<>'deleted'").bind(id).bind(customer).bind(shop).fetch_optional(&mut *tx).await?.ok_or(MISSING)?;
    let mut random = [0u8; 48];
    getrandom::getrandom(&mut random).map_err(|_| DOWN)?;
    let owner = URL_SAFE_NO_PAD.encode(&random[..24]);
    let replacement = URL_SAFE_NO_PAD.encode(&random[24..]);
    let key = format!("lock:service:modify:{id}");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let acquired: Option<String> = redis::cmd("SET")
            .arg(&key)
            .arg(&owner)
            .arg("NX")
            .arg("EX")
            .arg(60)
            .query_async(redis)
            .await?;
        if acquired.is_some() {
            break;
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(BUSY);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let result = tokio::time::timeout(Duration::from_secs(45), async {
        refresh(&mut tx, shop, customer, id, true).await?;
        sqlx::query(
            "UPDATE services SET sub_token=$1 WHERE id=$2 AND shop_id=$3 AND customer_id=$4",
        )
        .bind(replacement)
        .bind(id)
        .bind(shop)
        .bind(customer)
        .execute(&mut *tx)
        .await?;
        let data = detail(&mut tx, shop, customer, id, &HashMap::new()).await?;
        let still_owned: Option<String> = redis::cmd("GET").arg(&key).query_async(redis).await?;
        if still_owned.as_deref() != Some(&owner) {
            return Err(BUSY);
        }
        tx.commit().await?;
        Ok(data)
    })
    .await;
    let _:redis::RedisResult<i64>=redis::cmd("EVAL").arg("if redis.call('get',KEYS[1])==ARGV[1] then return redis.call('del',KEYS[1]) end return 0").arg(1).arg(key).arg(owner).query_async(redis).await;
    result.unwrap_or(Err(Fail(502, "panel_error")))
}
