use super::*;
use axum::{Json, http::StatusCode, response::IntoResponse};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;
const DENIED: Failure = Failure::HttpError(403, "forbidden");
pub(super) async fn rotate(ctx: &mut Context<'_>, id: i64) -> Result<Value> {
    let kind = sqlx::query_scalar::<_, String>(
        "SELECT kind FROM panels WHERE id=$1 AND shop_id=$2 FOR UPDATE",
    )
    .bind(id)
    .bind(ctx.shop)
    .fetch_optional(&mut *ctx.db)
    .await?
    .ok_or(Failure::NotFound)?;
    let mut bytes = Zeroizing::new([0u8; 32]);
    getrandom::getrandom(bytes.as_mut()).map_err(|_| Failure::Unavailable)?;
    let secret = match kind.as_str() {
        "remnawave" => bytes.iter().map(|b| format!("{b:02x}")).collect::<String>(),
        "marzban" | "pasarguard" | "rebecca" => URL_SAFE_NO_PAD.encode(&bytes[..24]),
        _ => return Err(Failure::HttpError(400, "webhooks_not_supported")),
    };
    let encrypted = stock::secret_cipher(b"webhook")?.encrypt(secret.as_bytes());
    sqlx::query(
        "UPDATE panels SET webhook_secret_enc=$1,updated_at=now() WHERE id=$2 AND shop_id=$3",
    )
    .bind(encrypted)
    .bind(id)
    .bind(ctx.shop)
    .execute(&mut *ctx.db)
    .await?;
    ctx.audit("panel.webhook_rotated", "panel", Some(id), None, None)
        .await?;
    let base = std::env::var("PUBLIC_URL").unwrap_or_default();
    Ok(json!({"secret":secret,"url":format!("{base}/api/webhooks/panel/{id}")}))
}

fn authorized(remna: bool, key: &[u8], headers: &HeaderMap, body: &[u8]) -> bool {
    if key.is_empty() {
        return false;
    }
    if !remna {
        return headers
            .get("x-webhook-secret")
            .is_some_and(|h| bool::from(h.as_bytes().ct_eq(key)));
    }
    let Some(value) = headers
        .get("x-remnawave-signature")
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let value = value.trim().to_ascii_lowercase();
    let hex = value.strip_prefix("sha256=").unwrap_or(&value);
    if hex.len() != 64 || !hex.is_ascii() {
        return false;
    }
    let mut bytes = [0u8; 32];
    for (i, b) in bytes.iter_mut().enumerate() {
        let Ok(n) = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16) else {
            return false;
        };
        *b = n;
    }
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(key) else {
        return false;
    };
    mac.update(body);
    mac.verify_slice(&bytes).is_ok()
}
async fn process(app: &App, panel: i64, headers: HeaderMap, body: Bytes) -> Result<Value> {
    let (kind, encrypted) = sqlx::query_as::<_, (String, String)>(
        "SELECT kind,webhook_secret_enc FROM panels WHERE id=$1 AND webhook_secret_enc IS NOT NULL",
    )
    .bind(panel)
    .fetch_optional(&app.db)
    .await?
    .ok_or(DENIED)?;
    let key = Zeroizing::new(
        stock::secret_cipher(b"webhook")?
            .decrypt(&encrypted)
            .map_err(|_| DENIED)?,
    );
    let remna = kind == "remnawave";
    if !authorized(remna, &key, &headers, &body) {
        return Err(DENIED);
    }
    let payload: Value =
        serde_json::from_slice(&body).map_err(|_| Failure::HttpError(400, "invalid_json"))?;
    if !matches!(
        kind.as_str(),
        "pasarguard" | "marzban" | "remnawave" | "rebecca"
    ) {
        return Err(Failure::HttpError(404, "webhooks_not_supported"));
    }
    let events = payload
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(&payload));
    let names = events
        .iter()
        .take(500)
        .filter_map(|v| {
            let data = if remna {
                v["data"]["username"].as_str()
            } else {
                None
            };
            data.or_else(|| v["user"]["username"].as_str())
                .filter(|s| !s.is_empty() && !s.contains('\0') && s.chars().count() <= 128)
        })
        .collect::<Vec<_>>();
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION READ WRITE")
        .execute(&mut *tx)
        .await?;
    // Serialize hints for this panel and recheck the key after a concurrent rotation.
    let (shop,enabled)=sqlx::query_as::<_,(i64,bool)>("SELECT shop_id::bigint,is_active AND NOT national_mode FROM panels WHERE id=$1 AND kind=$2 AND webhook_secret_enc=$3 FOR UPDATE").bind(panel).bind(kind).bind(encrypted).fetch_optional(&mut *tx).await?.ok_or(DENIED)?;
    let mut count = 0i64;
    if enabled && !names.is_empty() {
        // Each pending refresh covers subsequent hints. Running and finished jobs do not.
        count=sqlx::query_scalar("WITH targets AS (
 SELECT DISTINCT ON (panel_username) id FROM services WHERE shop_id=$1 AND panel_id=$2 AND panel_username=ANY($3) AND status<>'deleted' ORDER BY panel_username,id
 ), added AS (
 INSERT INTO jobs(shop_id,queue,kind,payload,status,attempts,max_attempts,run_at,created_at,updated_at)
 SELECT $1,'provision','refresh_service',json_build_object('service_id',t.id,'panel_id',$2::bigint),'queued',0,8,now(),now(),now()
 FROM targets t WHERE NOT EXISTS(SELECT FROM jobs j WHERE j.shop_id=$1 AND j.queue='provision' AND j.kind='refresh_service' AND j.status='queued' AND j.payload->>'service_id'=t.id::text)
 RETURNING id)
 SELECT count(*) FROM targets").bind(shop).bind(panel).bind(names).fetch_one(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(json!({"received":events.len(),"applied":0,"queued":count}))
}
pub(super) async fn receive(
    State(app): State<App>,
    Path(panel): Path<i64>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (status, result) = match process(&app, panel, headers, body).await {
        Ok(value) => (StatusCode::OK, value),
        Err(Failure::HttpError(code, detail)) => (
            StatusCode::from_u16(code).unwrap_or(StatusCode::FORBIDDEN),
            json!({"error":detail}),
        ),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error":"unavailable"}),
        ),
    };
    (status, [("cache-control", "no-store")], Json(result)).into_response()
}
#[test]
fn signed_body() {
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-remnawave-signature",
        "sha256=f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
            .parse()
            .unwrap(),
    );
    assert!(authorized(
        true,
        b"key",
        &headers,
        b"The quick brown fox jumps over the lazy dog"
    ));
    assert!(!authorized(true, b"key", &headers, b"other"));
    assert!(!authorized(false, b"key", &headers, b"other"));
}
