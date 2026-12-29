//! Public subscription assets shared with the transitional Python renderer.
use axum::{
    extract::Path,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use zeroize::Zeroizing;

fn marker(key: &[u8], host: &str) -> String {
    let host = host
        .split(':')
        .next()
        .unwrap_or_default()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(b"domain:");
    mac.update(host.as_bytes());
    let digest = mac.finalize().into_bytes();
    digest[..16].iter().map(|b| format!("{b:02x}")).collect()
}
pub async fn serve(Path(file): Path<String>, headers: HeaderMap) -> Response {
    const DAY: &str = "public, max-age=86400";
    const YEAR: &str = "public, max-age=31536000, immutable";
    const CSS: &str = "text/css; charset=utf-8";
    const JS: &str = "application/javascript";
    macro_rules! asset {
        ($path:literal) => {
            include_bytes!(concat!("../../../paurubot/assets/", $path)).as_slice()
        };
    }
    let (kind, cache, body) = match file.as_str() {
        "page.css" => (CSS, DAY, asset!("subscription/page.css")),
        "page.js" => (JS, DAY, asset!("subscription/page.js")),
        "sub.css" => (CSS, DAY, asset!("subscription/sub.css")),
        "sub.js" => (JS, DAY, asset!("subscription/sub.js")),
        "font400.ttf" => ("font/ttf", YEAR, asset!("fonts/Vazirmatn-Regular.ttf")),
        "font700.ttf" => ("font/ttf", YEAR, asset!("fonts/Vazirmatn-Bold.ttf")),
        "font900.ttf" => ("font/ttf", YEAR, asset!("fonts/Vazirmatn-Black.ttf")),
        "domain" => {
            let Ok(key) = std::env::var("MASTER_KEY").map(Zeroizing::new) else {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            };
            if key.len() < 32 {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            let host = headers
                .get(header::HOST)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default();
            return (
                [(header::CACHE_CONTROL, "no-store")],
                marker(key.as_bytes(), host),
            )
                .into_response();
        }
        _ => return (StatusCode::NOT_FOUND, "not found").into_response(),
    };
    (
        [(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, cache)],
        body,
    )
        .into_response()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn domain_normalization() {
        assert_eq!(
            marker(&[b'x'; 32], "Bot.Example.COM.:443"),
            "000984a1d3500594e19d4fe034d7ab5b"
        );
    }
    #[tokio::test]
    async fn allowlist() {
        for (file, kind) in [
            ("page.css", "text/css; charset=utf-8"),
            ("sub.js", "application/javascript"),
            ("font900.ttf", "font/ttf"),
        ] {
            let r = serve(Path(file.into()), HeaderMap::new()).await;
            assert_eq!(r.status(), 200);
            assert_eq!(r.headers()[header::CONTENT_TYPE], kind);
        }
        assert_eq!(
            serve(Path("OFL.txt".into()), HeaderMap::new())
                .await
                .status(),
            404
        );
    }
}
