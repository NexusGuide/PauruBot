//! Only request build summaries from GitHub after releasing the session transaction.
use super::{
    App,
    sessions::{self, Action},
};
use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

#[derive(serde::Deserialize)]
pub struct Params {
    branch: Option<String>,
}
struct Entry {
    repo: String,
    branch: String,
    at: Instant,
    data: Value,
}
static CACHE: Mutex<Vec<Entry>> = Mutex::const_new(Vec::new());
fn valid(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
}
pub async fn get(
    State(app): State<App>,
    headers: HeaderMap,
    q: Result<Query<Params>, QueryRejection>,
) -> Response {
    let Ok(Query(params)) = q else {
        return sessions::invalid(&headers, &["branch"]);
    };
    let branch = params.branch.unwrap_or_else(|| "dev".to_owned());
    if !valid(&branch) {
        return sessions::invalid(&headers, &["branch"]);
    }
    let auth = sessions::response(&app, &headers, Action::Builds).await;
    if !auth.status().is_success() {
        return auth;
    }
    let repo = std::env::var("PAURUBOT_GITHUB_REPO")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "NexusGuide/PauruBot".into());
    let data = summary(repo, branch).await;
    (
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Json(data),
    )
        .into_response()
}
async fn summary(repo: String, branch: String) -> Value {
    {
        let cache = CACHE.lock().await;
        if let Some(hit) = cache.iter().find(|e| {
            e.repo == repo && e.branch == branch && e.at.elapsed() < Duration::from_secs(15)
        }) {
            return hit.data.clone();
        }
    }
    let payload = match request(&repo, &branch).await {
        Ok(runs) => json!({"repo":repo,"branch":branch,"runs":runs,"error":null}),
        Err(error) => json!({"repo":repo,"branch":branch,"runs":[],"error":error}),
    };
    let mut cache = CACHE.lock().await;
    cache.retain(|e| {
        e.at.elapsed() < Duration::from_secs(15) && (e.repo != repo || e.branch != branch)
    });
    if cache.len() >= 32 {
        cache.remove(0);
    }
    cache.push(Entry {
        repo,
        branch,
        at: Instant::now(),
        data: payload.clone(),
    });
    payload
}
async fn request(repo: &str, branch: &str) -> Result<Vec<Value>, String> {
    let parts: Vec<_> = repo.split('/').collect();
    if parts.len() != 2 || parts.iter().any(|s| !valid(s) || matches!(*s, "." | "..")) {
        return Err("github_unreachable".into());
    }
    let unavailable = |_| "github_unreachable".to_owned();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("PauruBot-Admin")
        .build()
        .map_err(unavailable)?;
    let mut req = client
        .get(format!("https://api.github.com/repos/{repo}/actions/runs"))
        .query(&[("branch", branch), ("per_page", "6")])
        .header("Accept", "application/vnd.github+json");
    if let Some(token) = ["PAURUBOT_GITHUB_TOKEN", "GITHUB_TOKEN"]
        .iter()
        .filter_map(|s| std::env::var(s).ok())
        .find(|s| !s.is_empty())
    {
        req = req.bearer_auth(token);
    }
    let response = req.send().await.map_err(unavailable)?;
    if response.status() != 200 {
        return Err(format!("github_http_{}", response.status().as_u16()));
    }
    let body = response.json::<Value>().await.map_err(unavailable)?;
    Ok(project(&body, branch))
}
fn project(body: &Value, branch: &str) -> Vec<Value> {
    body["workflow_runs"].as_array().into_iter().flatten().take(6).map(|r|{
        let mut row=json!({"id":r["id"].as_u64().unwrap_or_default(),"run_number":r["run_number"].as_u64().unwrap_or_default(),
            "head_branch":r["head_branch"].as_str().unwrap_or(branch),"head_sha":r["head_sha"].as_str().unwrap_or_default().chars().take(7).collect::<String>()});
        for key in ["name","display_title","status","html_url","event"]{row[key]=json!(r[key].as_str().unwrap_or_default())}
        for key in ["conclusion","created_at","updated_at"]{row[key]=r[key].clone()}
        row
    }).collect()
}
#[test]
fn public_fields_only() {
    let rows = project(
        &json!({"workflow_runs":vec![json!({"id":4,"head_sha":"123456789","actor":"hidden"});8]}),
        "dev",
    );
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[0]["head_sha"], "1234567");
    assert!(rows[0].get("actor").is_none());
}
