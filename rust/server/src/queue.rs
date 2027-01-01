//! Transactional PostgreSQL queue. A token plus a live lease fences every worker mutation.
use pauru_core::retry;
use serde_json::Value;
use sqlx::{Error, PgConnection, Row};
type Result<T> = std::result::Result<T, Error>;

pub struct Job<'a> {
    pub shop: Option<i64>,
    pub queue: &'a str,
    pub kind: &'a str,
    pub payload: &'a Value,
    pub dedupe: Option<&'a str>,
    pub maximum: i32,
    pub delay_seconds: f64,
}

pub async fn enqueue(
    db: &mut PgConnection,
    job: Job<'_>,
    correlation: Option<&str>,
) -> Result<Option<i64>> {
    let mut payload = job.payload.clone();
    let obj = payload
        .as_object_mut()
        .ok_or_else(|| Error::Protocol("expected object payload".into()))?;
    if let Some(cid) = correlation.filter(|s| !s.is_empty()) {
        obj.entry("_cid").or_insert_with(|| Value::from(cid));
    }
    sqlx::query_scalar("INSERT INTO jobs(shop_id,queue,kind,payload,status,attempts,max_attempts,dedupe_key,run_at,created_at,updated_at)
 VALUES($1,$2,$3,$4,'queued',0,$5,$6,statement_timestamp()+make_interval(secs=>$7),statement_timestamp(),statement_timestamp())
 ON CONFLICT(dedupe_key) DO NOTHING RETURNING id")
 .bind(job.shop).bind(job.queue).bind(job.kind).bind(payload).bind(job.maximum).bind(job.dedupe).bind(job.delay_seconds)
 .fetch_optional(db).await
}
pub async fn ready(db: &mut PgConnection, names: &[String]) -> Result<Vec<String>> {
    sqlx::query_scalar(
        "SELECT DISTINCT name FROM unnest($1::text[]) name WHERE EXISTS
 (SELECT 1 FROM jobs WHERE queue=name AND run_at<=statement_timestamp() AND
 (status='queued' OR (status='running' AND lease_until<statement_timestamp())))",
    )
    .bind(names)
    .fetch_all(db)
    .await
}
pub struct Claim {
    pub id: i64,
    pub shop: Option<i64>,
    pub kind: String,
    pub payload: Value,
    pub attempts: i32,
    pub maximum: i32,
    token: String,
}
pub async fn claim(
    db: &mut PgConnection,
    queue: &str,
    limit: i64,
    seconds: i32,
) -> Result<Vec<Claim>> {
    claim_matching(db, queue, None, limit, seconds).await
}
pub async fn claim_matching(
    db: &mut PgConnection,
    queue: &str,
    kinds: Option<&[&str]>,
    limit: i64,
    seconds: i32,
) -> Result<Vec<Claim>> {
    if seconds <= 0 || limit < 0 {
        return Err(Error::Protocol("invalid lease or limit".into()));
    }
    let rows=sqlx::query("WITH due AS (
 SELECT id FROM jobs WHERE queue=$1 AND ($4::text[] IS NULL OR kind=ANY($4)) AND run_at<=statement_timestamp() AND
 (status='queued' OR (status='running' AND lease_until<statement_timestamp()))
 ORDER BY run_at,id LIMIT $2 FOR UPDATE SKIP LOCKED),
 leased AS (UPDATE jobs j SET status='running',claim_token=gen_random_uuid()::text,
 lease_until=statement_timestamp()+make_interval(secs=>$3::int),attempts=attempts+1,updated_at=statement_timestamp()
 FROM due WHERE j.id=due.id RETURNING j.*)
 SELECT id,shop_id,kind,payload,attempts,max_attempts,claim_token FROM leased ORDER BY run_at,id")
 .bind(queue).bind(limit).bind(seconds).bind(kinds).fetch_all(db).await?;
    rows.iter()
        .map(|r| {
            Ok(Claim {
                id: r.try_get(0)?,
                shop: r.try_get(1)?,
                kind: r.try_get(2)?,
                payload: r.try_get(3)?,
                attempts: r.try_get(4)?,
                maximum: r.try_get(5)?,
                token: r.try_get(6)?,
            })
        })
        .collect()
}
const OWNED: &str =
    " WHERE id=$1 AND claim_token=$2 AND status='running' AND lease_until>clock_timestamp()";
impl Claim {
    async fn change(
        &self,
        db: &mut PgConnection,
        set: &'static str,
        seconds: f64,
        error: Option<&str>,
    ) -> Result<bool> {
        let sql = format!(
            "UPDATE jobs SET updated_at=clock_timestamp(),{set} FROM (SELECT make_interval(secs=>$3) AS delay,left($4::text,2000) AS reason) data{OWNED}"
        );
        Ok(sqlx::query(&sql)
            .bind(self.id)
            .bind(&self.token)
            .bind(seconds)
            .bind(error)
            .execute(db)
            .await?
            .rows_affected()
            == 1)
    }
    pub async fn renew(&self, db: &mut PgConnection, seconds: i32) -> Result<bool> {
        if seconds <= 0 {
            return Err(Error::Protocol("invalid lease".into()));
        }
        self.change(
            db,
            "lease_until=clock_timestamp()+delay",
            seconds.into(),
            None,
        )
        .await
    }
    pub async fn complete(&self, db: &mut PgConnection) -> Result<bool> {
        self.change(
            db,
            "status='done',finished_at=clock_timestamp(),last_error=NULL,lease_until=NULL",
            0.,
            None,
        )
        .await
    }
    pub async fn defer(&self, db: &mut PgConnection, reason: &str, seconds: i32) -> Result<bool> {
        self.change(db,"status='queued',lease_until=NULL,run_at=clock_timestamp()+delay,last_error=reason,attempts=greatest(0,attempts-1)",seconds.into(),Some(reason)).await
    }
    pub async fn progress(&self, db: &mut PgConnection, payload: &Value) -> Result<bool> {
        if !payload.is_object() {
            return Err(Error::Protocol("expected object payload".into()));
        }
        let sql = format!("UPDATE jobs SET updated_at=clock_timestamp(),payload=$3{OWNED}");
        Ok(sqlx::query(&sql)
            .bind(self.id)
            .bind(&self.token)
            .bind(payload)
            .execute(db)
            .await?
            .rows_affected()
            == 1)
    }
    /// None signals lost ownership. Only a successful terminal update permits a dead-letter hook.
    pub async fn fail(
        &self,
        db: &mut PgConnection,
        error: &str,
        retry: bool,
        after: f64,
        jitter: f64,
    ) -> Result<Option<bool>> {
        if !after.is_finite() || after < 0. || !(0.8..=1.2).contains(&jitter) {
            return Err(Error::Protocol("invalid retry timing".into()));
        }
        let delay = retry::delay(
            self.attempts,
            self.maximum,
            retry,
            self.kind == "deliver_config_file",
            after,
            retry::backoff(self.attempts, jitter),
        );
        let set = if delay.is_none() {
            "status='dead',finished_at=clock_timestamp(),lease_until=NULL,last_error=reason"
        } else {
            "status='queued',run_at=clock_timestamp()+delay,lease_until=NULL,last_error=reason"
        };
        Ok(self
            .change(db, set, delay.unwrap_or_default(), Some(error))
            .await?
            .then_some(delay.is_none()))
    }
}

pub async fn retry_dead(db: &mut PgConnection, id: i64) -> Result<bool> {
    Ok(sqlx::query("UPDATE jobs SET status='queued',run_at=clock_timestamp(),attempts=0,finished_at=NULL,updated_at=clock_timestamp() WHERE id=$1 AND status IN ('dead','failed')").bind(id).execute(db).await?.rows_affected()==1)
}
pub async fn cancel(db: &mut PgConnection, id: i64) -> Result<bool> {
    Ok(sqlx::query("UPDATE jobs SET status='canceled',finished_at=clock_timestamp(),lease_until=NULL,updated_at=clock_timestamp() WHERE id=$1 AND status='queued'").bind(id).execute(db).await?.rows_affected()==1)
}
pub async fn clear_dead(db: &mut PgConnection, shop: i64, queue: Option<&str>) -> Result<u64> {
    Ok(sqlx::query("UPDATE jobs SET status='canceled',finished_at=clock_timestamp(),lease_until=NULL,updated_at=clock_timestamp() WHERE shop_id=$1 AND status IN ('dead','failed') AND ($2::text IS NULL OR queue=$2)").bind(shop).bind(queue).execute(db).await?.rows_affected())
}
