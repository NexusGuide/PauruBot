use super::*;
use axum::{Json, http::StatusCode, response::IntoResponse};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use zeroize::Zeroizing;
const DENIED: Failure = Failure::HttpError(403, "invalid_signature");

fn field(v: &Value, max: usize) -> String {
    let text = match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    text.chars().take(max).collect()
}
async fn process(app: &App, shop: i64, h: &HeaderMap, body: Bytes) -> Result<Value> {
    let signature = h
        .get("x-tronado-signature")
        .or_else(|| h.get("x-signature"))
        .and_then(|v| v.to_str().ok())
        .ok_or(DENIED)?
        .trim()
        .to_ascii_lowercase();
    let hex = signature.strip_prefix("sha256=").unwrap_or(&signature);
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(DENIED);
    }
    let mut expected = [0u8; 32];
    for (i, b) in expected.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|_| DENIED)?;
    }
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION READ WRITE")
        .execute(&mut *tx)
        .await?;
    let enc=sqlx::query_scalar::<_,Option<String>>("SELECT value->>'enc' FROM shop_settings WHERE shop_id=$1 AND key='tronado_ipn_key' FOR SHARE").bind(shop).fetch_optional(&mut *tx).await?.flatten().ok_or(DENIED)?;
    let key = Zeroizing::new(
        stock::secret_cipher(b"payment")?
            .decrypt(&enc)
            .map_err(|_| DENIED)?,
    );
    if key.is_empty() {
        return Err(DENIED);
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(&key).map_err(|_| DENIED)?;
    mac.update(&body);
    mac.verify_slice(&expected).map_err(|_| DENIED)?;
    let data: Value =
        serde_json::from_slice(&body).map_err(|_| Failure::HttpError(400, "invalid_json"))?;
    let mut event = field(&data["event_id"], 128);
    if event.is_empty() {
        event = field(&data["id"], 128)
    }
    let dispute = field(&data["dispute_id"], 96);
    if event.is_empty() || dispute.is_empty() {
        return Err(Failure::HttpError(422, "missing_dispute_fields"));
    }
    let payment = field(&data["order_id"], 128)
        .parse::<i64>()
        .ok()
        .filter(|n| *n > 0);
    let status = field(&data["status"], 32);
    let result=sqlx::query("INSERT INTO tronado_dispute_events(shop_id,payment_id,dispute_id,event_id,status,payload,created_at)
 VALUES($1,(SELECT id FROM payments WHERE shop_id=$1 AND id=$2),$3,$4,coalesce(nullif($5,''),'open'),$6,now()) ON CONFLICT(event_id) DO NOTHING").bind(shop).bind(payment).bind(dispute).bind(event).bind(status).bind(data).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(if result.rows_affected() == 0 {
        json!({"ok":true,"duplicate":true})
    } else {
        json!({"ok":true})
    })
}
pub(super) async fn receive(
    State(app): State<App>,
    Path(shop): Path<i64>,
    h: HeaderMap,
    body: Bytes,
) -> Response {
    let (status, result) = match process(&app, shop, &h, body).await {
        Ok(out) => (StatusCode::OK, out),
        Err(Failure::HttpError(code, detail)) => (
            StatusCode::from_u16(code).unwrap_or(StatusCode::FORBIDDEN),
            json!({"detail":detail}),
        ),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"detail":"unavailable"}),
        ),
    };
    (status, [("cache-control", "no-store")], Json(result)).into_response()
}
