//! Process one reseller job with a pre-approved, panel-specific transport.
use crate::{
    panel::{self, Change, Snapshot},
    token_api::Panel,
};
use redis::aio::MultiplexedConnection;
use serde_json::{Value, json};
use sqlx::{Connection, PgConnection};
use std::time::Duration;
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

/// Bounded operation: service lease outlives the HTTP budget, then is checked
/// again before commit. No automatic retry of an ambiguous transport failure.
pub async fn process(
    db: &mut PgConnection,
    redis: &mut MultiplexedConnection,
    panel_id: i64,
    panel: &Panel,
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
            .bind(id).bind(shop).bind(panel_id).fetch_optional(&mut *tx).await? else{return Ok(false)};
        let enable=data["action"]=="enable";
        let eligible=if enable{status=="disabled" && reason.as_deref()==Some("reseller")}else{matches!(status.as_str(),"active"|"on_hold"|"limited") && reason.is_none()};
        if suspended!=enable && eligible {
            let response=panel.user(&name,Some(enable)).await.map_err(Error::Panel)?;
            let expiry=date(&mut tx,&response["expire"]).await?;
            let online=date(&mut tx,&response["online_at"]).await?;
            let url=response["subscription_url"].as_str().filter(|s|!s.is_empty()).map(|s|{
                if s.starts_with("https://") || s.starts_with("http://"){s.to_owned()}else{format!("{}/{}",panel.base.as_str().trim_end_matches('/'),s.trim_start_matches('/'))}
            });
            let meta=if response["id"].is_null(){json!({})}else{json!({"id":response["id"]})};
            let snapshot=Snapshot{used:number(&response["used_traffic"])?,status:response["status"].as_str().ok_or(Error::Invalid)?,
                limits:Some((number(&response["data_limit"])?,expiry.as_deref())),online:online.as_deref(),url:url.as_deref(),data:&meta,client:None};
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
mod tests {
    use super::*;
    use axum::{
        Json, Router,
        routing::{post, put},
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    #[tokio::test]
    #[ignore = "requires local test PostgreSQL and Redis"]
    async fn reseller_worker() {
        let url = std::env::var("PAURU_TEST_DATABASE_URL")
            .unwrap()
            .replace("postgresql+asyncpg://", "postgresql://");
        assert!(url.contains("@127.0.0.1:") && url.ends_with("_test"));
        let mut db = PgConnection::connect(&url).await.unwrap();
        let redis_url = std::env::var("PAURU_TEST_REDIS_URL").unwrap();
        assert!(redis_url.starts_with("redis://127.0.0.1:"));
        let mut redis = redis::Client::open(redis_url)
            .unwrap()
            .get_multiplexed_async_connection()
            .await
            .unwrap();
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_micros() as i64;
        let key = format!("lock:service:modify:{id}");
        sqlx::raw_sql("SET search_path=pg_temp;
    CREATE TEMP TABLE jobs(id bigint,shop_id bigint,payload json,queue text,kind text,status text,run_at timestamptz,attempts int,finished_at timestamptz,updated_at timestamptz,claim_token text,lease_until timestamptz,last_error text);
    CREATE TEMP TABLE services(id bigint,shop_id bigint,panel_id bigint,customer_id bigint,panel_username text,status text,disabled_reason text,used_bytes bigint,data_limit bigint,expire_at timestamptz,online_at timestamptz,subscription_url text,panel_data json,alerts_sent json,sub_client text,sub_fetched_at timestamptz,pause_state json,synced_at timestamptz,updated_at timestamptz);
    CREATE TEMP TABLE reseller_profiles(shop_id bigint,customer_id bigint,suspended_at timestamptz);
    CREATE TEMP TABLE audit_log(shop_id bigint,actor_type text,action text,entity text,entity_id bigint,after json,created_at timestamptz,correlation_id text);
    CREATE TEMP TABLE shop_settings(shop_id bigint,key text,value json);
    INSERT INTO reseller_profiles VALUES(1,2,now());").execute(&mut db).await.unwrap();
        sqlx::query("INSERT INTO services VALUES($1,1,3,2,'alice','active')")
            .bind(id)
            .execute(&mut db)
            .await
            .unwrap();
        for (job, action) in [(1i64, "disable"), (2, "enable"), (3, "enable")] {
            sqlx::query("INSERT INTO jobs VALUES($1,1,$2,'bulk','service','queued',now(),0)")
                .bind(job)
                .bind(json!({"action":action,"reason":"reseller","service_id":id}))
                .execute(&mut db)
                .await
                .unwrap();
        }
        let count = Arc::new(AtomicUsize::new(0));
        let calls = count.clone();
        let router=Router::new().route("/api/admin/token",post(||async{Json(json!({"access_token":"test"}))}))
      .route("/api/user/alice",put(move|Json(data):Json<Value>|async move{
        calls.fetch_add(1,Ordering::SeqCst);
        Json(json!({"username":"alice","status":data["status"],"data_limit":100,"used_traffic":"32","expire":1893456000000i64,"online_at":"2025-01-01T00:00:00Z","subscription_url":"/sub/test"}))
      }));
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = socket.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(socket, router).await.unwrap() });
        let panel = Panel::new(
            format!("http://{addr}").parse().unwrap(),
            addr,
            crate::token_api::Driver::Marzban,
            "test".into(),
            "test".into(),
        )
        .unwrap();
        let ok: Option<String> = redis::cmd("SET")
            .arg(&key)
            .arg("python")
            .arg("NX")
            .arg("EX")
            .arg(60)
            .query_async(&mut redis)
            .await
            .unwrap();
        assert!(ok.is_some());
        assert!(!process(&mut db, &mut redis, 3, &panel, 1).await.unwrap());
        assert!(owner(&mut redis, &key, "python", true).await.unwrap());
        assert!(!process(&mut db, &mut redis, 4, &panel, 1).await.unwrap());
        assert!(process(&mut db, &mut redis, 3, &panel, 1).await.unwrap());
        assert!(!process(&mut db, &mut redis, 3, &panel, 1).await.unwrap());
        assert!(process(&mut db, &mut redis, 3, &panel, 2).await.unwrap());
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert!(sqlx::query_scalar::<_,bool>("SELECT status='disabled' AND disabled_reason='reseller' AND used_bytes=32 AND extract(epoch from expire_at)=1893456000 FROM services").fetch_one(&mut db).await.unwrap());
        sqlx::query("UPDATE reseller_profiles SET suspended_at=NULL")
            .execute(&mut db)
            .await
            .unwrap();
        assert!(process(&mut db, &mut redis, 3, &panel, 3).await.unwrap());
        assert_eq!(count.load(Ordering::SeqCst), 2);
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM audit_log")
                .fetch_one(&mut db)
                .await
                .unwrap(),
            2
        );
        assert!(
            sqlx::query_scalar::<_, bool>(
                "SELECT status='active' AND disabled_reason IS NULL FROM services"
            )
            .fetch_one(&mut db)
            .await
            .unwrap()
        );
        server.abort();
    }
}
