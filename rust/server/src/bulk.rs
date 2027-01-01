//! Process one reseller job with a pre-approved, panel-specific transport.
use crate::{
    panel::{self, Change, Snapshot},
    token_api::Panel,
};
use base64::{Engine, engine::general_purpose::URL_SAFE};
use redis::aio::MultiplexedConnection;
use serde_json::{Value, json};
use sqlx::{Connection, PgConnection};
use std::time::Duration;
use zeroize::Zeroizing;
#[derive(Debug)]
pub enum Error {
    Db(sqlx::Error),
    Redis(redis::RedisError),
    Panel(crate::token_api::Error),
    Invalid,
    Lost,
}
impl From<sqlx::Error> for Error {
    fn from(e: sqlx::Error) -> Self {
        Self::Db(e)
    }
}
impl From<redis::RedisError> for Error {
    fn from(e: redis::RedisError) -> Self {
        Self::Redis(e)
    }
}

fn number(v: &Value) -> Result<i64, Error> {
    v.as_i64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| *n >= 0)
        .ok_or(Error::Invalid)
}
async fn date(db: &mut PgConnection, v: &Value) -> Result<Option<String>, Error> {
    if v.is_null() || v == "" {
        return Ok(None);
    }
    let text = v
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string());
    if let Ok(n) = text.parse::<f64>() {
        if !n.is_finite() {
            return Err(Error::Invalid);
        }
        if n <= 0. {
            return Ok(None);
        }
        return Ok(Some(
            sqlx::query_scalar("SELECT to_timestamp($1)::text")
                .bind(if n > 1e11 { n / 1000. } else { n })
                .fetch_one(db)
                .await?,
        ));
    }
    if !text.contains('-') || text.len() > 64 {
        return Err(Error::Invalid);
    }
    Ok(Some(
        sqlx::query_scalar("SELECT $1::text::timestamptz::text")
            .bind(text)
            .fetch_one(db)
            .await?,
    ))
}

async fn owner(
    redis: &mut MultiplexedConnection,
    key: &str,
    token: &str,
    release: bool,
) -> Result<bool, Error> {
    let script = if release {
        "if redis.call('get',KEYS[1])==ARGV[1] then return redis.call('del',KEYS[1]) end return 0"
    } else {
        "if redis.call('get',KEYS[1])==ARGV[1] then return redis.call('expire',KEYS[1],60) end return 0"
    };
    Ok(redis::cmd("EVAL")
        .arg(script)
        .arg(1)
        .arg(key)
        .arg(token)
        .query_async(redis)
        .await?)
}

/// Operator-approved route, independent of the database and job payload.
pub struct Target {
    pub id: i64,
    pub base: reqwest::Url,
    pub address: std::net::SocketAddr,
    pub master: Zeroizing<String>,
}
pub fn allowed(ip: std::net::IpAddr, private: bool) -> bool {
    use std::net::{IpAddr, Ipv4Addr};
    match ip {
        IpAddr::V4(v) => {
            !matches!(
                v.octets(),
                [0 | 224..=255, ..]
                    | [169, 254, ..]
                    | [100, 64..=127, ..]
                    | [192, 0, 0, _]
                    | [198, 18 | 19, ..]
            ) && (private || !(v.is_private() || v.is_loopback()))
        }
        IpAddr::V6(v) => {
            let embedded = match v.segments() {
                [0x2002, a, b, ..] => Some(Ipv4Addr::from((u32::from(a) << 16) | u32::from(b))),
                [0x64, 0xff9b, 0, 0, 0, 0, _, _] | [0x64, 0xff9b, 1, ..] => {
                    Some(Ipv4Addr::from(u128::from(v) as u32))
                }
                _ => v.to_ipv4_mapped(),
            };
            if let Some(addr) = embedded {
                return allowed(addr.into(), private);
            }
            !(v.is_unspecified()
                || v.is_multicast()
                || v.is_unicast_link_local()
                || v.segments() == [0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254])
                && (private || !(v.is_unique_local() || v.is_loopback()))
        }
    }
}
impl Target {
    async fn connect(&self, db: &mut PgConnection, shop: i64) -> Result<Panel, Error> {
        use crate::token_api::Driver;
        let (kind, base, user, cipher, options, private) = sqlx::query_as::<
            _,
            (String, String, String, String, Value, bool),
        >(
            "SELECT kind,base_url,username,password_enc,options,allow_private_address FROM panels
          WHERE id=$1 AND shop_id=$2 AND is_active AND NOT national_mode
          AND tls_cert_pem IS NULL FOR SHARE SKIP LOCKED",
        )
        .bind(self.id)
        .bind(shop)
        .fetch_optional(db)
        .await?
        .ok_or(Error::Invalid)?;
        if !allowed(self.address.ip(), private)
            || reqwest::Url::parse(&base).map_err(|_| Error::Invalid)? != self.base
            || self.master.chars().count() < 32
        {
            return Err(Error::Invalid);
        }
        let driver = match kind.as_str() {
            "marzban" => Driver::Marzban,
            "pasarguard" => Driver::Pasarguard {
                legacy: options["legacy_paths"] == true,
            },
            _ => return Err(Error::Invalid),
        };
        let mut key = Zeroizing::new([0u8; 32]);
        hkdf::Hkdf::<sha2::Sha256>::new(Some(b"paurubot/secretbox/v1"), self.master.as_bytes())
            .expand(b"panel", key.as_mut())
            .map_err(|_| Error::Invalid)?;
        let encoded = Zeroizing::new(URL_SAFE.encode(key.as_slice()));
        let secret = fernet::Fernet::new(&encoded)
            .ok_or(Error::Invalid)?
            .decrypt(&cipher)
            .map_err(|_| Error::Invalid)?;
        let password = String::from_utf8(secret).map_err(|_| Error::Invalid)?;
        Panel::new(self.base.clone(), self.address, driver, user, password).map_err(Error::Panel)
    }
}

/// Scan a bounded page without claiming unrelated work. process rechecks the locked rows.
pub async fn pending(db: &mut PgConnection, panel: i64, after: i64) -> Result<Vec<i64>, Error> {
    Ok(sqlx::query_scalar("SELECT j.id FROM jobs j
      JOIN services s ON s.shop_id=j.shop_id AND s.id=CASE WHEN pg_input_is_valid(j.payload->>'service_id','bigint')
       THEN (j.payload->>'service_id')::bigint END
      JOIN panels p ON p.id=s.panel_id AND p.shop_id=s.shop_id
      WHERE j.id>$1 AND s.panel_id=$2 AND p.is_active AND NOT p.national_mode
      AND p.kind IN ('marzban','pasarguard') AND p.tls_cert_pem IS NULL
      AND j.queue='bulk' AND j.kind='service' AND j.status='queued' AND j.run_at<=now()
      AND j.payload->>'reason'='reseller' AND j.payload->>'action' IN ('enable','disable')
      AND j.payload->>'gift_target' IS NULL AND j.payload->>'staff_id' IS NULL AND j.payload->>'notify' IS NULL
      ORDER BY j.id LIMIT 10").bind(after).bind(panel).fetch_all(db).await?)
}

/// Bounded operation: service lease outlives the HTTP budget, then is checked
/// again before commit. No automatic retry of an ambiguous transport failure.
pub async fn process(
    db: &mut PgConnection,
    redis: &mut MultiplexedConnection,
    target: &Target,
    job: i64,
) -> Result<bool, Error> {
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION READ WRITE")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL TIME ZONE 'UTC'")
        .execute(&mut *tx)
        .await?;
    let Some((shop,data,token))=sqlx::query_as::<_,(i64,Value,String)>(
    "SELECT shop_id,payload,gen_random_uuid()::text FROM jobs WHERE id=$1 AND shop_id IS NOT NULL AND queue='bulk' AND kind='service'
     AND status='queued' AND run_at<=now() AND payload->>'reason'='reseller' AND payload->>'action' IN ('enable','disable')
     AND payload->>'gift_target' IS NULL AND payload->>'staff_id' IS NULL AND payload->>'notify' IS NULL FOR UPDATE SKIP LOCKED")
    .bind(job).fetch_optional(&mut *tx).await? else{return Ok(false)};
    let id = number(&data["service_id"])?;
    let key = format!("lock:service:modify:{id}");
    let locked: Option<String> = redis::cmd("SET")
        .arg(&key)
        .arg(&token)
        .arg("NX")
        .arg("EX")
        .arg(60)
        .query_async(redis)
        .await?;
    if locked.is_none() {
        return Ok(false);
    }
    let result=tokio::time::timeout(Duration::from_secs(45),async{
        let Some((name,status,reason,suspended))=sqlx::query_as::<_,(String,String,Option<String>,bool)>(
            "SELECT s.panel_username,s.status,s.disabled_reason,r.suspended_at IS NOT NULL FROM services s
             JOIN reseller_profiles r ON r.shop_id=s.shop_id AND r.customer_id=s.customer_id
             WHERE s.id=$1 AND s.shop_id=$2 AND s.panel_id=$3 FOR UPDATE OF s,r SKIP LOCKED")
            .bind(id).bind(shop).bind(target.id).fetch_optional(&mut *tx).await? else{return Ok(false)};
        let enable=data["action"]=="enable";
        let eligible=if enable{status=="disabled" && reason.as_deref()==Some("reseller")}else{matches!(status.as_str(),"active"|"on_hold"|"limited") && reason.is_none()};
        if suspended!=enable && eligible {
            let panel=target.connect(&mut tx,shop).await?;
            let current=panel.user(&name,None).await.map_err(Error::Panel)?;
            let response=match (enable,current["status"].as_str()){
                (true,Some("active"|"limited"|"expired"|"on_hold"))=>current,
                (true,Some("disabled"))|(false,Some("active"|"limited"|"on_hold"))=>{
                    if !owner(redis,&key,&token,false).await?{return Err(Error::Lost);}
                    panel.user(&name,Some(enable)).await.map_err(Error::Panel)?
                }
                // An existing remote disable may belong to a different operator.
                _=>return Err(Error::Invalid)
            };
            if !matches!((enable,response["status"].as_str()),
                (false,Some("disabled"))|(true,Some("active"|"limited"|"expired"|"on_hold"))){
                return Err(Error::Invalid);
            }
            let expiry=date(&mut tx,&response["expire"]).await?;
            let online=date(&mut tx,&response["online_at"]).await?;
            let app=response["sub_last_user_agent"].as_str().and_then(pauru_core::client_app::client_app);
            let fetched=if app.is_some(){date(&mut tx,&response["sub_updated_at"]).await?}else{None};
            let url=response["subscription_url"].as_str().filter(|s|!s.is_empty()).map(|s|{
                if s.starts_with("https://") || s.starts_with("http://"){s.to_owned()}else{format!("{}/{}",panel.base.as_str().trim_end_matches('/'),s.trim_start_matches('/'))}
            });
            let meta=if response["id"].is_null(){json!({})}else{json!({"id":response["id"]})};
            let snapshot=Snapshot{used:number(&response["used_traffic"])?,status:response["status"].as_str().ok_or(Error::Invalid)?,
                limits:Some((number(&response["data_limit"])?,expiry.as_deref())),online:online.as_deref(),url:url.as_deref(),data:&meta,client:app.as_deref().zip(fetched.as_deref())};
            if !panel::apply(&mut tx,shop,id,snapshot,if enable{Change::Enable}else{Change::Disable("reseller")}).await?{return Err(Error::Lost);}
            sqlx::query("INSERT INTO audit_log(shop_id,actor_type,action,entity,entity_id,after,created_at,correlation_id) VALUES($1,'system',$2,'service',$3,$4,now(),$5)")
             .bind(shop).bind(if enable{"service.enable"}else{"service.disable"}).bind(id).bind(json!({"reason":"reseller"})).bind(data["_cid"].as_str()).execute(&mut *tx).await?;
        }
        sqlx::query("UPDATE jobs SET status='done',attempts=attempts+1,finished_at=now(),updated_at=now(),claim_token=NULL,lease_until=NULL,last_error=NULL WHERE id=$1").bind(job).execute(&mut *tx).await?;
        if !owner(redis,&key,&token,false).await?{return Err(Error::Lost);}
        tx.commit().await?;
        Ok(true)
    }).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), owner(redis, &key, &token, true)).await;
    result.map_err(|_| Error::Lost)?
}

#[cfg(test)]
#[path = "../tests/unit/bulk.rs"]
mod tests;
