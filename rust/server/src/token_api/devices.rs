use super::*;
use std::collections::HashSet;
use std::net::IpAddr;

#[derive(Default)]
struct Addresses {
    seen: HashSet<IpAddr>,
    masked: Vec<String>,
}
impl Addresses {
    fn add(&mut self, raw: &Value) {
        let parsed;
        let rows = if let Some(s) = raw.as_str() {
            parsed = if s.trim_start().starts_with('[') {
                serde_json::from_str(s).unwrap_or_default()
            } else {
                json!(s.lines().collect::<Vec<_>>())
            };
            &parsed
        } else {
            raw
        };
        for value in rows.as_array().into_iter().flatten() {
            let Some(s) = value.get("ip").unwrap_or(value).as_str() else {
                continue;
            };
            let Ok(ip) = s
                .trim()
                .split(' ')
                .next()
                .unwrap_or_default()
                .parse::<IpAddr>()
            else {
                continue;
            };
            if self.seen.insert(ip) && self.masked.len() < 20 {
                self.masked
                    .push(pauru_core::fulfillment::mask_ip(&ip.to_string()))
            }
        }
    }
}

impl Panel {
    async fn cookies(&self) -> Result<Zeroizing<String>> {
        let response = self
            .client
            .post(self.path(&["login"]))
            .form(&[
                ("username", self.login.as_str()),
                ("password", self.password.as_str()),
            ])
            .send()
            .await
            .map_err(|_| Error::Transport)?;
        let value = Zeroizing::new(
            response
                .headers()
                .get_all("set-cookie")
                .iter()
                .filter_map(|s| s.to_str().ok()?.split(';').next())
                .filter(|s| s.contains('='))
                .collect::<Vec<_>>()
                .join("; "),
        );
        if value.is_empty() || read(response).await?["success"] != true {
            return Err(Error::InvalidResponse);
        }
        Ok(value)
    }

    async fn xui(&self, parts: &[&str], post: bool) -> Result<Value> {
        let Driver::Xui(token) = &self.driver else {
            return Err(Error::Config);
        };
        for retry in [false, true] {
            let url = self.path(parts);
            let request = if post {
                self.client.post(url)
            } else {
                self.client.get(url)
            };
            let request = match token {
                Some(token) => request.bearer_auth(token.as_str()),
                None => request.header("Cookie", self.cookies().await?.as_str()),
            };
            let response = request
                .header("Accept", "application/json")
                .header("X-Requested-With", "XMLHttpRequest")
                .send()
                .await
                .map_err(|_| Error::Transport)?;
            let status = response.status().as_u16();
            if !retry
                && token.is_none()
                && (matches!(status, 301 | 302 | 401 | 404)
                    || (status == 200
                        && !response.headers().get("content-type").is_some_and(|s| {
                            s.to_str().is_ok_and(|s| s.contains("application/json"))
                        })))
            {
                continue;
            }
            let mut raw = read(response).await?;
            if raw["success"] != true {
                return Err(Error::InvalidResponse);
            }
            return Ok(raw["obj"].take());
        }
        Err(Error::InvalidResponse)
    }

    pub(super) async fn service_options(&self) -> Result<Vec<Value>> {
        let xui = matches!(self.driver, Driver::Xui(_));
        let raw = if xui {
            self.xui(&["panel", "api", "inbounds", "list"], false)
                .await?
        } else {
            self.get(&["api", "v2", "services"]).await?
        };
        Ok(raw
            .get("services")
            .unwrap_or(&raw)
            .as_array()
            .ok_or(Error::InvalidResponse)?
            .iter()
            .filter_map(|row| {
                let id = match &row["id"] {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => return None,
                };
                let label = row[if xui { "remark" } else { "name" }]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&id);
                let title = if xui {
                    format!(
                        "{} · {}:{}",
                        label,
                        row["protocol"].as_str().unwrap_or_default(),
                        row["port"]
                    )
                } else {
                    label.to_owned()
                };
                Some(json!({"id":id,"title":title}))
            })
            .collect())
    }

    pub async fn devices(&self, name: &str, limit: i64) -> Result<Value> {
        if name.is_empty()
            || matches!(name, "." | "..")
            || name.contains(['/', '\\'])
            || name.chars().any(char::is_control)
        {
            return Err(Error::Config);
        }
        let mut addresses = Addresses::default();
        match self.driver {
            Driver::Xui(_) => {
                let data = match self
                    .xui(&["panel", "api", "inbounds", "clientIps", name], true)
                    .await
                {
                    Err(Error::Http(404)) => {
                        self.xui(&["panel", "api", "clients", "ips", name], true)
                            .await?
                    }
                    result => result?,
                };
                addresses.add(&data)
            }
            Driver::Rebecca(_) => {
                let raw = self.get(&["api", "core", "access", "insights"]).await?;
                for row in raw
                    .get("items")
                    .or_else(|| raw.get("data")?.get("items"))
                    .unwrap_or(&raw)
                    .as_array()
                    .ok_or(Error::InvalidResponse)?
                {
                    if row["user_key"] == name || row["user_label"] == name {
                        addresses.add(&row["sources"])
                    }
                }
            }
            _ => return Err(Error::Config),
        }
        Ok(json!({"count":addresses.seen.len(),"limit":limit,"addresses":addresses.masked}))
    }
}

#[test]
fn masked_and_bounded() {
    let mut list = Addresses::default();
    list.add(&json!("192.0.2.1 (time)\n192.0.2.1\ninvalid"));
    list.add(&json!("[{\"ip\":\"2001:db8::1\"},\"192.0.2.1\"]"));
    assert_eq!(list.masked, ["192.0.2.x", "2001:0db8:0000:…"]);
    for n in 1..30 {
        list.add(&json!([format!("192.0.2.{n}")]))
    }
    assert_eq!(list.seen.len(), 30);
    assert_eq!(list.masked.len(), 20);
}
