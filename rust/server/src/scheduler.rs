//! Only claim tasks implemented by this process. Other flags belong to other workers.
use super::{App, maintenance};
use redis::aio::ConnectionManager;
use serde_json::{Value, json};
use std::{
    error::Error,
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;
const CLAIM: &str = r#"
if ARGV[1]=='0' and redis.call('EXISTS',KEYS[2])==0 then return 0 end
if not redis.call('SET',KEYS[1],ARGV[2],'EX',ARGV[3],'NX') then return 0 end
redis.call('DEL',KEYS[2])
return 1"#;
const FINISH: &str = r#"
if redis.call('GET',KEYS[1])~=ARGV[1] then return 0 end
local ok,prev=pcall(cjson.decode,redis.call('GET',KEYS[2]) or '{}')
local count=0
if ok and type(prev)=='table' then count=tonumber(prev.run_count) or 0 end
local state=cjson.decode(ARGV[2])
state.run_count=count+1
redis.call('SET',KEYS[2],cjson.encode(state),'EX',1209600)
redis.call('DEL',KEYS[1])
return 1"#;

struct Task {
    name: &'static str,
    default: u64,
    next: Instant,
}
impl Task {
    fn schedule(&self, settings: &Value, now: Instant) -> (bool, Duration) {
        let cfg = &settings[self.name];
        let seconds = cfg["interval_seconds"]
            .as_u64()
            .filter(|n| (30..=604800).contains(n))
            .unwrap_or(self.default);
        (
            cfg["enabled"] != false && self.next <= now,
            Duration::from_secs(seconds),
        )
    }

    async fn tick(
        &mut self,
        app: &App,
        cache: &mut ConnectionManager,
        settings: &Value,
    ) -> Result<()> {
        let start = Instant::now();
        let (due, interval) = self.schedule(settings, start);
        if settings[self.name]["enabled"] == false {
            self.next = self.next.max(start + interval);
        }
        let lock = format!("lock:periodic:{}", self.name);
        let mut bytes = [0u8; 16];
        getrandom::getrandom(&mut bytes).map_err(|_| "entropy unavailable")?;
        let timeout = if self.name == "ledger.reconcile" {
            Duration::from_millis(u64::from(
                crate::sql_limits::Limits::load(true)?.statement_ms,
            )) + Duration::from_secs(5)
        } else {
            Duration::from_secs(90)
        };
        let claimed: i64 = redis::cmd("EVAL")
            .arg(CLAIM)
            .arg(2)
            .arg(&lock)
            .arg(format!("cron:run_now:{}", self.name))
            .arg(u8::from(due))
            .arg(bytes.as_slice())
            .arg(timeout.as_secs() + 30)
            .query_async(cache)
            .await?;
        if claimed == 0 {
            return Ok(());
        }
        self.next = start + interval;
        let result = tokio::time::timeout(timeout, maintenance::run(app, self.name)).await;
        let ok = matches!(result, Ok(Ok(())));
        let time:String=sqlx::query_scalar("SELECT to_char(clock_timestamp() AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"+00:00\"')").fetch_one(&app.db).await?;
        let state = json!({"last_run_at":time,"last_duration_ms":start.elapsed().as_millis(),"last_status":if ok{"ok"}else{"error"},"last_error":if ok{None}else{Some("maintenance failed")}});
        let saved: i64 = redis::cmd("EVAL")
            .arg(FINISH)
            .arg(2)
            .arg(lock)
            .arg(format!("cron:state:{}", self.name))
            .arg(bytes.as_slice())
            .arg(state.to_string())
            .query_async(cache)
            .await?;
        if saved != 1 {
            return Err("lease expired".into());
        }
        if !ok {
            return Err("maintenance failed".into());
        }
        Ok(())
    }
}

pub(super) async fn run(app: &App, once: bool) -> Result<()> {
    let registry: Vec<(&str, &str, u64, bool)> =
        serde_json::from_str(include_str!("management/periodic.json"))?;
    let mut tasks: Vec<Task> = registry
        .into_iter()
        .filter(|t| {
            matches!(
                t.0,
                "ledger.reconcile"
                    | "usage_history.cleanup"
                    | "guests.cleanup"
                    | "foxima_temp_texts_sweep"
                    | "foxima_telemetry_prune"
                    | "jobs.cleanup"
                    | "audit.cleanup"
                    | "tickets.auto_close"
                    | "ticket_media.cleanup"
            )
        })
        .map(|(name, _, default, _)| Task {
            name,
            default,
            next: Instant::now(),
        })
        .collect();
    let mut cache = app.cache.get_connection_manager().await?;
    let mut settings = Value::Null;
    let mut refresh = Instant::now();
    loop {
        if Instant::now() >= refresh {
            settings=sqlx::query_scalar("SELECT value FROM shop_settings WHERE key='cron_overrides' AND shop_id=(SELECT id FROM shops WHERE parent_id IS NULL ORDER BY id LIMIT 1)").fetch_optional(&app.db).await?.unwrap_or_default();
            refresh = Instant::now() + Duration::from_secs(15);
        }
        let mut failed = false;
        for task in &mut tasks {
            if task.tick(app, &mut cache, &settings).await.is_err() {
                eprintln!("{} tick failed", task.name);
                failed = true;
            }
        }
        if once {
            return if failed {
                Err("maintenance tick failed".into())
            } else {
                Ok(())
            };
        }
        tokio::select! {_=super::shutdown()=>return Ok(()),_=tokio::time::sleep(Duration::from_secs(1))=>{}}
    }
}
