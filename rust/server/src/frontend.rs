use super::App;
use axum::{
    Router,
    extract::{Path, State},
    http::{StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::get,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use tokio::fs;

pub fn routes() -> Router<App> {
    let mut router = Router::new()
        .route("/", get(|| async { Redirect::temporary("/admin/") }))
        .route("/assets/{file}", get(asset));
    for name in ["admin", "app"] {
        router = router
            .route(
                &format!("/{name}"),
                get(move || async move { Redirect::temporary(&format!("/{name}/")) }),
            )
            .route(
                &format!("/{name}/"),
                get(move |State(app): State<App>| async move { spa(app, name, "").await }),
            )
            .route(
                &format!("/{name}/{{*path}}"),
                get(
                    move |State(app): State<App>, Path(path): Path<String>| async move {
                        spa(app, name, &path).await
                    },
                ),
            );
    }
    router
}

fn content(body: Vec<u8>, mime: &'static str, cache: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, cache),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        body,
    )
        .into_response()
}

async fn read(app: &App, folder: &str, file: &str) -> Option<Vec<u8>> {
    if file.contains(['/', '\\']) || file.starts_with('.') {
        return None;
    }
    let base = fs::canonicalize(app.root.join(folder)).await.ok()?;
    if base.parent() != Some(fs::canonicalize(&app.root).await.ok()?.as_path()) {
        return None;
    }
    let candidate = fs::canonicalize(base.join(file)).await.ok()?;
    if candidate.parent() != Some(base.as_path()) || !fs::metadata(&candidate).await.ok()?.is_file()
    {
        return None;
    }
    fs::read(candidate).await.ok()
}
async fn asset(State(app): State<App>, Path(file): Path<String>) -> Response {
    let mime = match file.rsplit('.').next().unwrap_or_default() {
        "js" | "mjs" => "application/javascript",
        "css" => "text/css",
        "woff2" => "font/woff2",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "jpg" | "jpeg" => "image/jpeg",
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    match read(&app, "assets", &file).await {
        Some(bytes) => content(bytes, mime, "public, max-age=3600"),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn branded(app: &App, name: &str, file: &str, base: &[u8]) -> Option<Vec<u8>> {
    let raw: String=sqlx::query_scalar("SELECT value::text FROM shop_settings WHERE shop_id = (SELECT id FROM shops WHERE parent_id IS NULL ORDER BY id LIMIT 1) AND key=$1")
        .bind(format!("install_{name}")).fetch_optional(&app.db).await.ok()??;
    let data: Value = serde_json::from_str(&raw).ok()?;
    if file != "manifest.webmanifest" {
        return STANDARD
            .decode(data.get("icons")?.get(file)?.as_str()?)
            .ok()
            .filter(|v| !v.is_empty());
    }
    let mut manifest: Value = serde_json::from_slice(base).ok()?;
    if let Some(title) = data
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        manifest["name"] = json!(title);
        manifest["short_name"] = json!(title);
    }
    let rev = data.get("revision")?.as_str()?;
    for icon in manifest.get_mut("icons")?.as_array_mut()? {
        let src = icon.get("src")?.as_str()?;
        icon["src"] = json!(format!("{src}?v={rev}"));
    }
    serde_json::to_vec(&manifest).ok()
}

async fn spa(app: App, name: &str, path: &str) -> Response {
    let mime = match path {
        "manifest.webmanifest" => Some("application/manifest+json"),
        "sw.js" | "launch.js" => Some("application/javascript"),
        "icon-192.png"
        | "icon-512.png"
        | "icon-maskable-512.png"
        | "apple-touch-icon.png"
        | "favicon.png" => Some("image/png"),
        _ => None,
    };
    if let Some(mime) = mime
        && let Some(mut bytes) = read(&app, name, path).await
    {
        if !path.ends_with(".js") {
            bytes = branded(&app, name, path, &bytes).await.unwrap_or(bytes);
        }
        return content(bytes, mime, "no-cache");
    }
    match read(&app, name, "index.html").await {
        Some(bytes) => content(bytes, "text/html; charset=utf-8", "no-cache"),
        None => (StatusCode::SERVICE_UNAVAILABLE, "frontend is not built").into_response(),
    }
}
