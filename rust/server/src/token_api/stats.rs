use super::*;

fn number(row: &Value, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|k| {
        row[k]
            .as_f64()
            .or_else(|| row[k].as_str()?.trim().parse::<f64>().ok())
            .filter(|n| n.is_finite())
    })
}
fn whole(row: &Value, keys: &[&str]) -> Option<i64> {
    number(row, keys).map(|v| v as i64)
}
fn figures(row: &Value) -> Value {
    let mut out = json!({"version":row["version"].as_str(),"cpu_percent":number(row,&["cpu_usage","cpu_percent","cpu"]).map(|n|(n.clamp(0.,100.)*10.).round_ties_even()/10.)});
    for (field, keys) in [
        ("users_total", &["total_user", "total_users"][..]),
        ("users_active", &["users_active", "active_users"]),
        ("users_online", &["online_users", "users_online"]),
        ("cpu_cores", &["cpu_cores", "cores"]),
        ("mem_used", &["mem_used", "memory_used", "ram_used"]),
        ("mem_total", &["mem_total", "memory_total", "ram_total"]),
        (
            "traffic_in",
            &["incoming_bandwidth", "downlink", "incoming"],
        ),
        ("traffic_out", &["outgoing_bandwidth", "uplink", "outgoing"]),
        ("speed_in", &["incoming_bandwidth_speed", "downlink_speed"]),
        ("speed_out", &["outgoing_bandwidth_speed", "uplink_speed"]),
    ] {
        out[field] = json!(whole(row, keys))
    }
    out
}
fn quota(admin: &Value) -> Value {
    let role = &admin["role"];
    let owner = role["is_owner"] == true
        || role.as_object().is_none_or(|o| o.is_empty())
            && (admin["is_sudo"] == true || admin["is_owner"] == true);
    let mut limits = role["limits"].as_object().cloned().unwrap_or_default();
    if let Some(fields) = admin.as_object() {
        limits.extend(fields.clone())
    }
    let merged = Value::Object(limits);
    json!({"username":admin["username"].as_str(),"owner":owner,
    "role":role["name"].as_str().filter(|n|!n.is_empty()).or(owner.then_some("owner")),
    "users":whole(admin,&["total_users","users_count"]),"max_users":whole(&merged,&["max_users","users_max"]),
    "used_traffic":whole(admin,&["used_traffic","traffic_used"]),"data_limit":whole(&merged,&["data_limit","max_traffic","traffic_limit"]),
    "disabled":admin["is_disabled"]==true})
}

fn key(id: &Value) -> String {
    id.as_str().map_or_else(|| id.to_string(), str::to_owned)
}

impl Panel {
    pub async fn system(&self) -> Result<Value> {
        let raw = self.get(&["api", "system"]).await?;
        if !raw.is_object() {
            return Err(Error::InvalidResponse);
        }
        Ok(figures(&raw))
    }
    pub async fn stats(&self) -> Result<Value> {
        let mut stats = self.system().await?;
        let raw = self.get(&["api", "nodes"]).await.unwrap_or_default();
        let mut nodes = Vec::new();
        let mut live = std::collections::HashMap::new();
        if matches!(self.driver, Driver::Pasarguard { .. }) {
            match self.get(&["api", "nodes", "realtime_stats"]).await {
                Ok(Value::Object(map)) => live.extend(map),
                Ok(Value::Array(rows)) => {
                    for row in rows {
                        live.insert(key(row.get("node_id").unwrap_or(&row["id"])), row);
                    }
                }
                _ => {}
            }
            if let Ok(admin) = self.get(&["api", "admin"]).await
                && admin.is_object()
            {
                stats["admin"] = quota(&admin)
            }
        }
        for row in raw
            .get("nodes")
            .unwrap_or(&raw)
            .as_array()
            .into_iter()
            .flatten()
            .filter(|v| v.is_object())
        {
            let id = key(&row["id"]);
            let mut node = json!({"id":row["id"],"name":row["name"].as_str().filter(|s|!s.is_empty()).unwrap_or(&id),
            "status":row["status"].as_str().filter(|s|!s.is_empty()).unwrap_or("unknown"),
            "message":row["message"].as_str().filter(|s|!s.is_empty()).map(|s|s.chars().take(200).collect::<String>()),
            "uplink":whole(row,&["uplink"]),"downlink":whole(row,&["downlink"])});
            if let Some(data) = live.get(&id)
                && let Value::Object(fields) = figures(data)
            {
                for (field, value) in fields {
                    if field != "version" && !value.is_null() {
                        node[field] = value
                    }
                }
            }
            nodes.push(node);
        }
        stats["nodes"] = json!(nodes);
        Ok(stats)
    }
}
