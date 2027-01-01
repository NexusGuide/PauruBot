//! Development listener, intentionally loopback-only until API parity.
#![forbid(unsafe_code)]
mod admin;
mod builds;
mod catalog;
mod commerce;
mod correlation;
mod customers;
mod dashboard;
mod directory;
mod domains;
mod frontend;
mod inbox;
mod job_actions;
mod maintenance;
mod management;
mod migrate;
mod mini;
mod notify;
mod readiness;
mod roles;
mod scheduler;
mod search;
mod services;
mod sessions;
mod sql_limits;
mod subscription_assets;
mod telegram;
mod tickets;
mod timestamps;

use axum::{
    Json, Router,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use redis::aio::ConnectionManager;
use serde_json::{Value, json};
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::{env, path::PathBuf, sync::Arc, time::Duration};
use tokio::{net::TcpListener, sync::OnceCell, time::timeout};

const VERSION: &str = env!("PAURU_VERSION");
const HEAD: &str = "0062_referrer_lookup";
type App = Arc<Services>;
struct Services {
    db: PgPool,
    cache: redis::Client,
    redis: OnceCell<ConnectionManager>,
    root: PathBuf,
}
async fn health() -> Json<Value> {
    Json(json!({"status":"ok","version":VERSION}))
}
async fn ready(State(app): State<App>) -> Response {
    let check = async {
        let versions = sqlx::query_scalar::<_, String>("SELECT version_num FROM alembic_version")
            .fetch_all(&app.db)
            .await
            .ok()?;
        if versions != [HEAD] {
            return None;
        }
        let mut con = app
            .redis
            .get_or_try_init(|| app.cache.get_connection_manager())
            .await
            .ok()?
            .clone();
        let pong: String = redis::cmd("PING").query_async(&mut con).await.ok()?;
        (pong == "PONG").then_some(())
    };
    if matches!(timeout(Duration::from_secs(3), check).await, Ok(Some(()))) {
        Json(json!({"status":"ready","version":VERSION})).into_response()
    } else {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"status":"not_ready"})),
        )
            .into_response()
    }
}

#[derive(serde::Deserialize)]
struct Ask {
    domain: Option<String>,
}
async fn tls(State(app): State<App>, Query(q): Query<Ask>) -> StatusCode {
    let Some(host) = q.domain.as_deref().and_then(domains::normalize) else {
        return StatusCode::NOT_FOUND;
    };
    let query =
        sqlx::query_scalar::<_, bool>("SELECT EXISTS (SELECT 1 FROM shop_domains WHERE host=$1)")
            .bind(host)
            .fetch_one(&app.db);
    match timeout(Duration::from_secs(3), query).await {
        Ok(Ok(true)) => StatusCode::OK,
        Ok(Ok(false)) => StatusCode::NOT_FOUND,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    }
}
async fn shutdown() {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("SIGTERM");
        tokio::select! {_=term.recv()=>(),_=tokio::signal::ctrl_c()=>()}
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}
#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if env::args().nth(1).as_deref() == Some("--version") {
        println!("{VERSION}");
        return Ok(());
    }
    let reconcile = match env::args().nth(1).as_deref() {
        Some("reconcile") => true,
        Some(
            "telegram-once" | "telegram-worker" | "notify-worker" | "notify-once" | "migrate"
            | "maintenance-worker" | "maintenance-once" | "maintenance" | "setup-token"
            | "reseller-job" | "reseller-worker" | "fulfill-topup" | "topup-worker" | "topup-once",
        ) if matches!(
            env::var("ENVIRONMENT").as_deref(),
            Ok("test" | "development")
        ) =>
        {
            false
        }
        None | Some("api") => false,
        _ => {
            return Err(
                "expected api, telegram-worker, telegram-once, notify-worker, notify-once, migrate, maintenance, maintenance-worker, maintenance-once, setup-token, reconcile, reseller-job, reseller-worker, topup-worker, topup-once, fulfill-topup (development only) or --version".into(),
            );
        }
    };
    let url = env::var("DATABASE_URL")
        .map_err(|_| "missing DATABASE_URL")?
        .replacen("postgresql+asyncpg://", "postgresql://", 1);
    let migrate = env::args().nth(1).as_deref() == Some("migrate");
    let owner = if migrate {
        env::var("DATABASE_OWNER_URL")
            .ok()
            .filter(|v| !v.is_empty())
            .map(|v| v.replacen("postgresql+asyncpg://", "postgresql://", 1))
    } else {
        None
    };
    if let Some(owner) = &owner {
        roles::check_endpoints(owner, &url)?;
    }
    let limits = sql_limits::Limits::load(reconcile || migrate)?;
    let db = PgPoolOptions::new()
        .max_connections(limits.connections)
        .acquire_timeout(Duration::from_millis(limits.acquire_ms.into()))
        .after_connect(move |conn, _| {
            Box::pin(async move {
                sqlx::query("SET TIME ZONE 'UTC'")
                    .execute(&mut *conn)
                    .await?;
                sqlx::query("SET default_transaction_read_only = on")
                    .execute(&mut *conn)
                    .await?;
                sqlx::query("SELECT set_config('statement_timeout', $1, false)")
                    .bind(format!("{}ms", limits.statement_ms))
                    .execute(conn)
                    .await?;
                Ok(())
            })
        })
        .connect_lazy(owner.as_deref().unwrap_or(&url))
        .map_err(|_| "invalid DATABASE_URL")?;
    if migrate {
        return migrate::run(&db, owner.as_ref().map(|_| url.as_str())).await;
    }
    if let Some(cmd @ ("reseller-job" | "reseller-worker")) = env::args().nth(1).as_deref() {
        let job: Option<i64> = if cmd == "reseller-job" {
            Some(env::args().nth(2).ok_or("missing job id")?.parse()?)
        } else {
            None
        };
        let target = pauru_server::bulk::Target {
            id: env::var("PAURU_PANEL_ID")?.parse()?,
            base: env::var("PAURU_PANEL_URL")?.parse()?,
            address: env::var("PAURU_PANEL_ADDR")?.parse()?,
            master: zeroize::Zeroizing::new(env::var("MASTER_KEY")?),
        };
        if job.is_some_and(|id| id <= 0) || target.id <= 0 || target.base.scheme() != "https" {
            return Err("invalid reseller job configuration".into());
        }
        let mut redis = redis::Client::open(env::var("REDIS_URL")?)
            .map_err(|_| "invalid Redis configuration")?
            .get_multiplexed_async_connection()
            .await
            .map_err(|_| "Redis unavailable")?;
        let mut cursor = 0;
        loop {
            let mut conn = db.acquire().await.map_err(|_| "database unavailable")?;
            let jobs = match job {
                Some(id) => vec![id],
                None => pauru_server::bulk::pending(&mut conn, target.id, cursor)
                    .await
                    .map_err(|_| "queue scan failed")?,
            };
            let full = jobs.len() == 10;
            for id in jobs {
                cursor = id;
                let done = pauru_server::bulk::process(&mut conn, &mut redis, &target, id)
                    .await
                    .map_err(|_| {
                        format!("reseller job {id} failed. Check panel state before retrying")
                    })?;
                if done || job.is_some() {
                    println!("job={id} completed={done}");
                }
            }
            drop(conn);
            if job.is_some() {
                return Ok(());
            }
            if !full {
                cursor = 0;
            }
            tokio::select! {
                _=tokio::signal::ctrl_c()=>return Ok(()),
                _=tokio::time::sleep(Duration::from_millis(if full{10}else{2000}))=>{}
            }
        }
    }
    if let Some(cmd @ ("topup-worker" | "topup-once")) = env::args().nth(1).as_deref() {
        let mut cursor = 0;
        loop {
            let batch = pauru_server::topup::drain(&db, cursor)
                .await
                .map_err(|_| "topup queue transaction failed")?;
            cursor = batch.next;
            if batch.credited + batch.deferred + batch.failed > 0 || cmd == "topup-once" {
                println!(
                    "credited={} deferred={} failed={}",
                    batch.credited, batch.deferred, batch.failed
                );
            }
            if cmd == "topup-once" {
                return if batch.failed > 0 {
                    Err("topup processing failed".into())
                } else {
                    Ok(())
                };
            }
            if cursor == 0 {
                tokio::select! {
                    _=tokio::signal::ctrl_c()=>return Ok(()),
                    _=tokio::time::sleep(Duration::from_secs(2))=>{}
                }
            }
        }
    }
    if env::args().nth(1).as_deref() == Some("fulfill-topup") {
        let args: Vec<_> = env::args().skip(2).collect();
        let [shop, payment] = args.as_slice() else {
            return Err("expected shop ID and payment ID".into());
        };
        let result = pauru_server::topup::fulfill(&db, shop.parse()?, payment.parse()?)
            .await
            .map_err(|_| "topup failed")?;
        println!("{result:?}");
        db.close().await;
        return Ok(());
    }
    if reconcile {
        let drift = pauru_server::ledger::reconcile(&db)
            .await
            .map_err(|_| "ledger query failed")?;
        db.close().await;
        if drift.is_empty() {
            println!("ledger is consistent");
            return Ok(());
        }
        for (code, cached, actual) in drift {
            println!("DRIFT account={code} cached={cached} actual={actual}");
        }
        std::process::exit(1);
    }
    let cache = redis::Client::open(env::var("REDIS_URL").map_err(|_| "missing REDIS_URL")?)
        .map_err(|_| "invalid REDIS_URL")?;
    let root = PathBuf::from(env::var_os("FRONTEND_DIR").unwrap_or_else(|| "frontend/dist".into()));
    let app = Arc::new(Services {
        db,
        cache,
        redis: OnceCell::new(),
        root,
    });
    if let Some(cmd @ ("telegram-worker" | "telegram-once")) = env::args().nth(1).as_deref() {
        return telegram::run(&app, cmd == "telegram-once").await;
    }
    if let Some(cmd @ ("notify-worker" | "notify-once")) = env::args().nth(1).as_deref() {
        return notify::run(&app, cmd == "notify-once").await;
    }
    if let Some(cmd @ ("maintenance-worker" | "maintenance-once")) = env::args().nth(1).as_deref() {
        return scheduler::run(&app, cmd == "maintenance-once").await;
    }
    if env::args().nth(1).as_deref() == Some("maintenance") {
        let task = env::args().nth(2).ok_or("missing maintenance task")?;
        if env::args().len() != 3 {
            return Err("unexpected maintenance argument".into());
        }
        return maintenance::run(&app, &task).await;
    }
    if env::args().nth(1).as_deref() == Some("setup-token") {
        let code = sessions::login::issue_setup_token(&app).await?;
        println!("{code}");
        return Ok(());
    }
    let mutations = if env::var("PAURU_RUST_JOB_WRITES").as_deref() == Ok("1") {
        job_actions::routes()
    } else {
        Router::new()
    };
    let router = Router::new()
        .merge(mutations)
        .merge(mini::routes())
        .merge(telegram::routes())
        .route("/s/_/{file}", get(subscription_assets::serve))
        .merge(management::routes())
        .route("/api/admin/search", get(search::get))
        .merge(inbox::routes())
        .merge(commerce::routes())
        .merge(customers::routes())
        .merge(services::routes())
        .merge(sessions::login::routes())
        .merge(tickets::routes())
        .merge(catalog::routes())
        .merge(directory::routes())
        .route("/api/admin/dashboard", get(dashboard::get))
        .route("/api/admin/system/builds", get(builds::get))
        .route("/api/admin/readiness", get(readiness::get))
        .route("/healthz", get(health))
        .route("/api/auth/sessions", get(sessions::sessions))
        .route("/api/auth/me", get(sessions::me))
        .route("/api/auth/logout", axum::routing::post(sessions::logout))
        .route("/api/admin/audit.csv", get(admin::export))
        .route("/api/admin/audit", get(admin::audit))
        .route("/api/admin/jobs", get(admin::jobs))
        .route("/readyz", get(ready))
        .route("/internal/tls-ask", get(tls))
        .merge(frontend::routes())
        .layer(axum::middleware::from_fn(correlation::layer))
        .with_state(app.clone());
    let port = env::var("PAURU_RUST_PORT")
        .unwrap_or_else(|_| "8081".into())
        .parse::<u16>()?;
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
    eprintln!(
        "pauru-server {VERSION} listening on {}",
        listener.local_addr()?
    );
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown())
        .await?;
    app.db.close().await;
    Ok(())
}
