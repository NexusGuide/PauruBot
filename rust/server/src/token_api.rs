//! Shared authenticated Marzban and PasarGuard HTTP operations.
//! The caller supplies the approved socket address from panel egress policy.
mod devices;
mod stats;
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
    Xui(Option<Zeroizing<String>>),
    Rebecca(Option<Zeroizing<String>>),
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
        Self::with_certificate(base, approved, driver, login, password, None)
    }
    pub fn with_certificate(
        base: Url,
        approved: SocketAddr,
        driver: Driver,
        login: String,
        password: String,
        pem: Option<&str>,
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
            .resolve(host, approved);
        let client = if let Some(pem) = pem {
            let cert = reqwest::Certificate::from_pem(pem.as_bytes()).map_err(|_| Error::Config)?;
            client
                .tls_built_in_root_certs(false)
                .add_root_certificate(cert)
        } else {
            client
        };
        let client = client.build().map_err(|_| Error::Config)?;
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
        match &self.driver {
            Driver::Rebecca(Some(token)) => {
                return if stale.is_some() {
                    Err(Error::Http(401))
                } else {
                    Ok(token.clone())
                };
            }
            Driver::Xui(_) => return Err(Error::Config),
            _ => (),
        }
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
    async fn get(&self, parts: &[&str]) -> Result<Value> {
        self.get_page(parts, &[]).await
    }
    async fn get_page(&self, parts: &[&str], query: &[(&str, usize)]) -> Result<Value> {
        let mut token = self.fresh(None).await?;
        for retry in [false, true] {
            let response = self
                .client
                .get(self.path(parts))
                .query(query)
                .bearer_auth(token.as_str())
                .header("Accept", "application/json")
                .send()
                .await
                .map_err(|_| Error::Transport)?;
            if response.status().as_u16() != 401 || retry {
                return read(response).await;
            }
            token = self.fresh(Some(token.as_str())).await?;
        }
        Err(Error::Http(401))
    }
    pub async fn options(&self) -> Result<Vec<Value>> {
        if matches!(self.driver, Driver::Rebecca(_) | Driver::Xui(_)) {
            return self.service_options().await;
        }
        if !matches!(self.driver, Driver::Marzban) {
            return self.groups().await;
        }
        let raw = self.get(&["api", "inbounds"]).await?;
        let mut options = Vec::new();
        for (protocol, rows) in raw.as_object().ok_or(Error::InvalidResponse)? {
            if rows.is_null() {
                continue;
            }
            for row in rows.as_array().ok_or(Error::InvalidResponse)? {
                if let Some(tag) = row["tag"].as_str().filter(|s| !s.is_empty()) {
                    options.push(json!({"id":format!("{protocol}:{tag}"),"title":format!("{protocol} · {tag}")}));
                }
            }
        }
        Ok(options)
    }
    pub async fn admins(&self) -> Result<Value> {
        use std::collections::{BTreeMap, HashSet};
        let raw = self.get_page(&["api", "admins"], &[("limit", 500)]).await?;
        let names = raw
            .get("admins")
            .or_else(|| raw.get("items"))
            .unwrap_or(&raw)
            .as_array()
            .ok_or(Error::InvalidResponse)?;
        let mut counts = BTreeMap::new();
        for name in names
            .iter()
            .filter_map(|n| n["username"].as_str())
            .filter(|s| !s.is_empty())
        {
            counts.insert(name.to_owned(), 0usize);
        }
        let mut seen = HashSet::new();
        let mut offset = 0;
        while offset < 50_000 {
            let raw = self
                .get_page(&["api", "users"], &[("offset", offset), ("limit", 200)])
                .await?;
            let rows = raw
                .get("users")
                .unwrap_or(&raw)
                .as_array()
                .ok_or(Error::InvalidResponse)?;
            let previous = seen.len();
            for user in rows {
                let Some(name) = user["username"].as_str().filter(|s| !s.is_empty()) else {
                    continue;
                };
                if !seen.insert(name.to_owned()) {
                    continue;
                }
                let admin = &user["admin"];
                if let Some(owner) = admin
                    .get("username")
                    .unwrap_or(admin)
                    .as_str()
                    .filter(|s| !s.is_empty())
                {
                    *counts.entry(owner.to_owned()).or_default() += 1;
                }
            }
            offset += rows.len();
            if seen.len() == previous
                || raw
                    .get("total")
                    .and_then(Value::as_u64)
                    .map_or(rows.len() < 200, |total| offset as u64 >= total)
            {
                break;
            }
        }
        let admins: Vec<_> = counts
            .into_iter()
            .map(|(username, users)| json!({"username":username,"users":users}))
            .collect();
        Ok(json!({"admins":admins,"total":seen.len()}))
    }
    pub async fn groups(&self) -> Result<Vec<Value>> {
        if !matches!(self.driver, Driver::Pasarguard { .. }) {
            return Err(Error::Config);
        }
        for path in [&["api", "groups"][..], &["api", "groups", "simple"][..]] {
            let raw = match self.get(path).await {
                Err(Error::Http(403..=405)) => continue,
                other => other?,
            };
            let rows = raw
                .get("groups")
                .unwrap_or(&raw)
                .as_array()
                .ok_or(Error::InvalidResponse)?;
            return Ok(rows
                .iter()
                .filter_map(|row| {
                    let id = match &row["id"] {
                        Value::Number(n) => n.to_string(),
                        Value::String(s) => s.clone(),
                        _ => return None,
                    };
                    let title = row["name"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&id);
                    Some(json!({"id":id,"title":title}))
                })
                .collect());
        }
        let admin = self.get(&["api", "admin"]).await?;
        let ids = admin["role"]["access"]["allowed_group_ids"]
            .as_array()
            .filter(|v| !v.is_empty())
            .ok_or(Error::Http(403))?;
        ids.iter()
            .map(|v| {
                let id = v
                    .as_u64()
                    .or_else(|| v.as_str()?.parse().ok())
                    .ok_or(Error::InvalidResponse)?;
                Ok(json!({"id":id.to_string(),"title":format!("#{id}")}))
            })
            .collect()
    }
    pub async fn admin_roles(&self) -> Result<Vec<Value>> {
        if !matches!(self.driver, Driver::Pasarguard { .. }) {
            return Err(Error::Config);
        }
        let raw = match self.get(&["api", "admin-roles", "simple"]).await {
            Err(Error::Http(404)) => match self.get(&["api", "admin-roles"]).await {
                Err(Error::Http(404)) => return Ok(vec![]),
                other => other?,
            },
            other => other?,
        };
        let rows = raw
            .get("roles")
            .unwrap_or(&raw)
            .as_array()
            .ok_or(Error::InvalidResponse)?;
        Ok(rows
            .iter()
            .filter_map(|row| {
                if !matches!(
                    row.get("is_owner"),
                    None | Some(Value::Null | Value::Bool(false))
                ) {
                    return None;
                }
                let id = match &row["id"] {
                    Value::Number(n) => n.to_string(),
                    Value::String(s) => s.clone(),
                    _ => return None,
                };
                let title = row["name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&id);
                Some(json!({"id":id,"title":title}))
            })
            .collect())
    }
    pub async fn user(&self, name: &str, enabled: Option<bool>) -> Result<Value> {
        self.user_call(name, enabled, false).await
    }
    pub async fn revoke(&self, name: &str) -> Result<Value> {
        self.user_call(name, None, true).await
    }
    async fn user_call(&self, name: &str, enabled: Option<bool>, revoke: bool) -> Result<Value> {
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
            let mut url = if modern {
                self.path(&["api", "user", "by-username", name])
            } else {
                self.path(&["api", "user", name])
            };
            if revoke {
                url.path_segments_mut()
                    .map_err(|_| Error::Config)?
                    .push("revoke_sub");
            }
            let request = match enabled {
                None if revoke => self.client.post(url),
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
#[path = "../tests/unit/token_api.rs"]
mod tests;
