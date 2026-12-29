//! Shared authenticated Marzban and PasarGuard HTTP operations.
//! The caller supplies the approved socket address from panel egress policy.
use reqwest::{Client, Response, Url};
use serde_json::{Value, json};
use std::{net::SocketAddr, time::Duration};
use tokio::sync::Mutex;
use zeroize::Zeroizing;
#[derive(Debug, PartialEq)]
pub enum Error {
    Config,
    Transport,
    Http(u16),
    InvalidResponse,
}
type Result<T> = std::result::Result<T, Error>;
pub enum Driver {
    Marzban,
    Pasarguard { legacy: bool },
}
pub struct Panel {
    client: Client,
    pub(crate) base: Url,
    driver: Driver,
    login: String,
    password: Zeroizing<String>,
    token: Mutex<Option<Zeroizing<String>>>,
}
async fn read(mut response: Response) -> Result<Value> {
    if !response.status().is_success() {
        return Err(Error::Http(response.status().as_u16()));
    }
    let mut body = Zeroizing::new(Vec::new());
    while let Some(bytes) = response.chunk().await.map_err(|_| Error::Transport)? {
        if body.len() + bytes.len() > 1_048_576 {
            return Err(Error::InvalidResponse);
        }
        body.extend_from_slice(&bytes);
    }
    serde_json::from_slice(&body).map_err(|_| Error::InvalidResponse)
}
impl Panel {
    pub fn new(
        base: Url,
        approved: SocketAddr,
        driver: Driver,
        login: String,
        password: String,
    ) -> Result<Self> {
        let host = base.host_str().ok_or(Error::Config)?;
        if !(base.scheme() == "https"
            || (cfg!(test) && base.scheme() == "http" && approved.ip().is_loopback()))
            || !base.username().is_empty()
            || base.password().is_some()
            || base.query().is_some()
            || base.fragment().is_some()
            || base.port_or_known_default() != Some(approved.port())
            || host
                .trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| approved.ip() != ip)
        {
            return Err(Error::Config);
        }
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(12))
            .connect_timeout(Duration::from_secs(4))
            .resolve(host, approved)
            .build()
            .map_err(|_| Error::Config)?;
        Ok(Self {
            client,
            base,
            login,
            password: Zeroizing::new(password),
            driver,
            token: Mutex::new(None),
        })
    }
    fn path(&self, parts: &[&str]) -> Url {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .expect("HTTP base")
            .pop_if_empty()
            .extend(parts);
        url
    }
    async fn fresh(&self, stale: Option<&str>) -> Result<Zeroizing<String>> {
        let mut guard = self.token.lock().await;
        if let Some(t) = guard.as_ref().filter(|v| Some(v.as_str()) != stale) {
            return Ok(t.clone());
        }
        let response = self
            .client
            .post(self.path(&["api", "admin", "token"]))
            .form(&[
                ("username", self.login.as_str()),
                ("password", self.password.as_str()),
                ("grant_type", "password"),
            ])
            .send()
            .await
            .map_err(|_| Error::Transport)?;
        let mut data = read(response).await?;
        let Value::String(token) = data
            .get_mut("access_token")
            .ok_or(Error::InvalidResponse)?
            .take()
        else {
            return Err(Error::InvalidResponse);
        };
        if token.is_empty() {
            return Err(Error::InvalidResponse);
        }
        let t = Zeroizing::new(token);
        *guard = Some(t.clone());
        Ok(t)
    }
    pub async fn user(&self, name: &str, enabled: Option<bool>) -> Result<Value> {
        if name.is_empty()
            || matches!(name, "." | "..")
            || name.contains(['/', '\\'])
            || name.chars().any(char::is_control)
        {
            return Err(Error::Config);
        }
        let mut modern = matches!(self.driver, Driver::Pasarguard { legacy: false });
        let mut token = self.fresh(None).await?;
        let mut refreshed = false;
        loop {
            let url = if modern {
                self.path(&["api", "user", "by-username", name])
            } else {
                self.path(&["api", "user", name])
            };
            let request = match enabled {
                None => self.client.get(url),
                Some(on) => self
                    .client
                    .put(url)
                    .json(&json!({"status":if on{"active"}else{"disabled"}})),
            };
            let response = request
                .bearer_auth(token.as_str())
                .header("Accept", "application/json")
                .send()
                .await
                .map_err(|_| Error::Transport)?;
            match response.status().as_u16() {
                401 if !refreshed => {
                    token = self.fresh(Some(token.as_str())).await?;
                    refreshed = true;
                }
                404 | 405 if modern => {
                    modern = false;
                }
                _ => {
                    let user = read(response).await?;
                    if user["username"].as_str() != Some(name) {
                        return Err(Error::InvalidResponse);
                    }
                    return Ok(user);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Json, Router,
        http::{HeaderMap, StatusCode},
        routing::{get, post, put},
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    #[tokio::test]
    async fn shared_login_refresh_and_legacy_fallback() {
        let count = Arc::new(AtomicUsize::new(0));
        let calls = count.clone();
        let router = Router::new()
            .route(
                "/prefix/api/admin/token",
                post(move |form: String| async move {
                    assert!(
                        form.contains("grant_type=password") && form.contains("password=a%26b")
                    );
                    Json(json!({"access_token":calls.fetch_add(1,Ordering::SeqCst).to_string()}))
                }),
            )
            .route(
                "/prefix/api/user/by-username/alice",
                put(|h: HeaderMap| async move {
                    if h["authorization"] == "Bearer 0" {
                        StatusCode::UNAUTHORIZED
                    } else {
                        StatusCode::METHOD_NOT_ALLOWED
                    }
                }),
            )
            .route(
                "/prefix/api/user/alice",
                put(|h: HeaderMap, Json(body): Json<Value>| async move {
                    assert_eq!(h["authorization"], "Bearer 1");
                    assert_eq!(body, json!({"status":"disabled"}));
                    Json(json!({"username":"alice","status":"disabled"}))
                }),
            )
            .route(
                "/prefix/api/user/by-username/bob",
                get(|| async { Json(json!({"username":"alice"})) }),
            )
            .route(
                "/prefix/api/user/by-username/denied",
                get(|| async { StatusCode::FORBIDDEN }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let panel = Arc::new(
            Panel::new(
                format!("http://mock.invalid:{}/prefix/", addr.port())
                    .parse()
                    .unwrap(),
                addr,
                Driver::Pasarguard { legacy: false },
                "admin".into(),
                "a&b".into(),
            )
            .unwrap(),
        );
        let mut tasks = tokio::task::JoinSet::new();
        for _ in 0..8 {
            let panel = panel.clone();
            tasks.spawn(async move { panel.user("alice", Some(false)).await });
        }
        while let Some(r) = tasks.join_next().await {
            assert_eq!(r.unwrap().unwrap()["status"], "disabled");
        }
        assert_eq!(count.load(Ordering::SeqCst), 2);
        assert_eq!(panel.user("bob", None).await, Err(Error::InvalidResponse));
        assert_eq!(panel.user("denied", None).await, Err(Error::Http(403)));
        assert_eq!(panel.user("..", None).await, Err(Error::Config));
        server.abort();
    }
}
