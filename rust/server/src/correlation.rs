//! Carry the same request ID in the response header and API errors.
use axum::{
    Json,
    extract::Request,
    http::{HeaderValue, StatusCode},
    middleware::Next,
    response::IntoResponse,
    response::Response,
};

pub async fn layer(mut req: Request, next: Next) -> Result<Response, StatusCode> {
    let incoming = req.headers().get("x-request-id").filter(|v| {
        let s = v.as_bytes();
        (8..=64).contains(&s.len())
            && s.iter().any(u8::is_ascii_alphanumeric)
            && s.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-')
    });
    let id = if let Some(value) = incoming {
        value.clone()
    } else {
        let mut bytes = [0; 16];
        getrandom::getrandom(&mut bytes).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        HeaderValue::from_str(&format!("{:032x}", u128::from_be_bytes(bytes)))
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    };
    req.headers_mut().insert("x-request-id", id.clone());
    let mut response = if !req.method().is_safe() && !allowed_origin(req.headers()) {
        (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"error":"bad_origin","correlation_id":id.to_str().ok()})),
        )
            .into_response()
    } else {
        next.run(req).await
    };
    response.headers_mut().insert("x-request-id", id);
    Ok(response)
}

fn allowed_origin(headers: &axum::http::HeaderMap) -> bool {
    if headers
        .get("sec-fetch-site")
        .is_some_and(|s| s == "cross-site")
    {
        return false;
    }
    let Some(value) = headers.get("origin").or_else(|| headers.get("referer")) else {
        return true;
    };
    let Ok(value) = value.to_str() else {
        return false;
    };
    let Some(host) = headers.get("host").and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let url = std::env::var("PUBLIC_URL").unwrap_or_default();
    [format!("http://{host}"), url].iter().any(|base| {
        let base = base.trim_end_matches('/');
        !base.is_empty()
            && (value == base
                || (headers.get("origin").is_none()
                    && value
                        .strip_prefix(base)
                        .is_some_and(|path| path.starts_with('/'))))
    })
}
