//! Carry the same request ID in the response header and API errors.
use axum::{
    extract::Request,
    http::{HeaderValue, StatusCode},
    middleware::Next,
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
    let mut response = next.run(req).await;
    response.headers_mut().insert("x-request-id", id);
    Ok(response)
}
