//! Start only the compiled binary, with no executable search path or Python environment.
use serde_json::{Value, json};
use sqlx::{Connection, PgConnection, postgres::PgConnectOptions};
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn command(db: &str, redis: &str) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_pauru-server"));
    c.env_clear()
        .env("PATH", "/nonexistent")
        .env("ENVIRONMENT", "test")
        .env("DATABASE_URL", db)
        .env("REDIS_URL", redis)
        .env("PUBLIC_URL", "http://127.0.0.1")
        .env("PAURU_RUST_LOGIN", "1")
        .env("PAURU_RUST_PORT", "0");
    c
}

async fn exercise(db: &str, redis: &str) {
    for verb in ["migrate", "migrate", "reconcile"] {
        let out = command(db, redis).arg(verb).output().unwrap();
        assert!(
            out.status.success(),
            "{verb}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let out = command(db, redis).arg("setup-token").output().unwrap();
    assert!(out.status.success());
    let token = String::from_utf8(out.stdout).unwrap();
    let mut server = Server(
        command(db, redis)
            .arg("api")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut line = String::new();
    BufReader::new(server.0.stderr.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let address = line.split_whitespace().last().unwrap();
    assert!(address.starts_with("127.0.0.1:"));
    let url = |path: &str| format!("http://{address}/{path}");
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(60))
        .build()
        .unwrap();
    assert!(
        client
            .get(url("readyz"))
            .send()
            .await
            .unwrap()
            .status()
            .is_success()
    );
    let credentials = json!({"username":"standalone","password":"temporary-test-only"});
    let mut body = credentials.clone();
    body["token"] = json!(token.trim());
    body["shop_title"] = json!("فروشگاه آزمایشی");
    let made = client
        .post(url("api/setup/complete"))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(made.status(), 200);
    let response = client
        .post(url("api/auth/login"))
        .json(&credentials)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let cookie = response.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let user = response.json::<Value>().await.unwrap();
    assert_eq!(user["id"], 1);
    let read = |path: &str| client.get(url(path)).header("cookie", &cookie);
    let dashboard = read("api/admin/dashboard")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(dashboard["customers"], 0);
    let logout = client
        .post(url("api/auth/logout"))
        .header("cookie", &cookie)
        .header("x-csrf-token", user["csrf_token"].as_str().unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(logout.status(), 200);
    assert_eq!(read("api/auth/me").send().await.unwrap().status(), 401);
}

#[tokio::test]
#[ignore = "uses an isolated local test database and dedicated Redis database"]
async fn bootstrap() {
    let url = std::env::var("PAURU_TEST_DATABASE_URL")
        .unwrap()
        .replace("postgresql+asyncpg://", "postgresql://");
    let opts = url.parse::<PgConnectOptions>().unwrap();
    assert!(
        matches!(opts.get_host(), "127.0.0.1" | "localhost")
            && opts.get_database().unwrap().ends_with("_test")
            && !url.contains('?')
    );
    let redis = std::env::var("PAURU_TEST_REDIS_URL").unwrap();
    assert!(redis.starts_with("redis://127.0.0.1:") || redis.starts_with("redis://localhost:"));
    let mut db = PgConnection::connect_with(&opts).await.unwrap();
    let mut raw = [0u8; 16];
    getrandom::getrandom(&mut raw).unwrap();
    let schema = format!("native_{}", u128::from_le_bytes(raw));
    sqlx::query(&format!("CREATE SCHEMA {schema}"))
        .execute(&mut db)
        .await
        .unwrap();
    let scoped = format!("{url}?options=-csearch_path%3D{schema}");
    let result = tokio::spawn(async move { exercise(&scoped, &redis).await }).await;
    sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
        .execute(&mut db)
        .await
        .unwrap();
    result.unwrap();
}
