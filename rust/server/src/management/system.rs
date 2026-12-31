use super::*;

pub(super) async fn read(c: &mut Context<'_>, op: Op) -> Result<Value> {
    if op == MigrationLast {
        let root: Option<i64> =
            sqlx::query_scalar("SELECT id FROM shops WHERE parent_id IS NULL ORDER BY id LIMIT 1")
                .fetch_optional(&mut *c.db)
                .await?;
        if root != Some(c.shop) {
            return Err(Failure::Forbidden);
        }
        return Ok(Value::Null);
    }
    Ok(sqlx::query_scalar::<_, Value>(
        "SELECT value FROM shop_settings WHERE shop_id=$1 AND key='cron_overrides'",
    )
    .bind(c.shop)
    .fetch_optional(&mut *c.db)
    .await?
    .unwrap_or_default())
}

pub(super) async fn finish(app: &App, shop: i64, op: Op, data: &mut Value) -> Result<()> {
    let mut cache = app
        .redis
        .get_or_try_init(|| app.cache.get_connection_manager())
        .await
        .map_err(|_| Failure::Unavailable)?
        .clone();
    if op == MigrationLast {
        let raw: Option<String> = redis::cmd("GET")
            .arg(format!("migration:{shop}:last"))
            .query_async(&mut cache)
            .await
            .map_err(|_| Failure::Unavailable)?;
        let report: Value = raw
            .filter(|s| !s.is_empty())
            .map(|s| serde_json::from_str(&s))
            .transpose()
            .map_err(|_| Failure::Unavailable)?
            .unwrap_or_default();
        *data = json!({"report":report});
        return Ok(());
    }
    let tasks: Vec<(&str, &str, i64, bool)> =
        serde_json::from_str(include_str!("periodic.json")).map_err(|_| Failure::Unavailable)?;
    let keys: Vec<_> = tasks
        .iter()
        .map(|t| format!("cron:state:{}", t.0))
        .collect();
    let states: Vec<Option<Vec<u8>>> = redis::cmd("MGET")
        .arg(keys)
        .query_async(&mut cache)
        .await
        .unwrap_or_default();
    let mut items = Vec::with_capacity(tasks.len());
    for (i, (name, category, default, protected)) in tasks.into_iter().enumerate() {
        let state: Value = states
            .get(i)
            .and_then(Option::as_deref)
            .and_then(|b| serde_json::from_slice(b).ok())
            .unwrap_or_default();
        let custom = data[name]["interval_seconds"].as_i64();
        let effective = custom
            .filter(|n| (30..=604800).contains(n))
            .unwrap_or(default);
        let enabled = protected || data[name]["enabled"].as_bool().unwrap_or(true);
        let count = state["run_count"]
            .as_i64()
            .or_else(|| state["run_count"].as_str()?.parse().ok())
            .unwrap_or(0);
        items.push(json!({"name":name,"category":category,"default_interval":default,"effective_interval":effective,"custom_interval":custom,"enabled":enabled,"protected":protected,"last_run_at":state["last_run_at"],"last_duration_ms":state["last_duration_ms"],"last_status":state["last_status"],"last_error":state["last_error"],"run_count":count}));
    }
    *data = json!({"items":items});
    Ok(())
}

#[derive(serde::Deserialize)]
struct Change {
    enabled: Option<bool>,
    interval_seconds: Option<i64>,
    #[serde(default)]
    reset_interval: bool,
}

pub(super) async fn change(c: &mut Context<'_>, req: Request<'_>) -> Result<Value> {
    let name = req.text_key.ok_or(Failure::NotFound)?;
    let tasks: Vec<(&str, &str, i64, bool)> =
        serde_json::from_str(include_str!("periodic.json")).map_err(|_| Failure::Unavailable)?;
    let (_, _, default, protected) = tasks
        .into_iter()
        .find(|t| t.0 == name)
        .ok_or(Failure::NotFound)?;
    if req.op == RunCron {
        let mut cache = req
            .app
            .redis
            .get_or_try_init(|| req.app.cache.get_connection_manager())
            .await
            .map_err(|_| Failure::Unavailable)?
            .clone();
        let _: () = redis::cmd("SET")
            .arg(format!("cron:run_now:{name}"))
            .arg("1")
            .arg("EX")
            .arg(300)
            .query_async(&mut cache)
            .await
            .map_err(|_| Failure::Unavailable)?;
        c.audit(
            "system.cron_run",
            "cron",
            None,
            None,
            Some(json!({"name":name})),
        )
        .await?;
        return Ok(json!({"ok":true,"name":name}));
    }
    let body: Change =
        serde_json::from_value(req.body.clone()).map_err(|_| Failure::Invalid(vec![]))?;
    if protected && body.enabled == Some(false) {
        return Err(Failure::Rule("cron_protected"));
    }
    if body
        .interval_seconds
        .is_some_and(|v| !(30..=604800).contains(&v))
    {
        return Err(Failure::Rule("cron_interval_invalid"));
    }
    sqlx::query("SELECT id FROM shops WHERE id=$1 FOR UPDATE")
        .bind(c.shop)
        .fetch_one(&mut *c.db)
        .await?;
    let raw: Option<Value> = sqlx::query_scalar(
        "SELECT value FROM shop_settings WHERE shop_id=$1 AND key='cron_overrides' FOR UPDATE",
    )
    .bind(c.shop)
    .fetch_optional(&mut *c.db)
    .await?;
    let mut settings = raw.and_then(|v| v.as_object().cloned()).unwrap_or_default();
    settings.retain(|_, v| v.is_object());
    let mut entry = settings.remove(name).unwrap_or_else(|| json!({}));
    if let Some(enabled) = body.enabled {
        entry["enabled"] = json!(enabled);
    }
    if body.reset_interval {
        if let Some(map) = entry.as_object_mut() {
            map.remove("interval_seconds");
        }
    } else if let Some(interval) = body.interval_seconds {
        entry["interval_seconds"] = json!(interval);
    }
    let enabled = protected || entry["enabled"].as_bool().unwrap_or(true);
    let custom = entry["interval_seconds"].as_i64();
    if !enabled || custom.is_some() {
        settings.insert(name.to_owned(), entry.clone());
    }
    if settings.len() > 60 {
        return Err(Failure::Rule("cron_overrides_invalid"));
    }
    for (key, value) in &settings {
        if key.is_empty()
            || key.chars().count() > 64
            || value.get("enabled").is_some_and(|v| !v.is_boolean())
        {
            return Err(Failure::Rule("cron_overrides_invalid"));
        }
        if key == "worker.heartbeat" && value["enabled"] == false {
            return Err(Failure::Rule("cron_protected"));
        }
        if !value["interval_seconds"].is_null()
            && !value["interval_seconds"]
                .as_i64()
                .is_some_and(|v| (30..=604800).contains(&v))
        {
            return Err(Failure::Rule("cron_interval_invalid"));
        }
    }
    sqlx::query("INSERT INTO shop_settings(shop_id,key,value) VALUES($1,'cron_overrides',$2) ON CONFLICT(shop_id,key) DO UPDATE SET value=excluded.value").bind(c.shop).bind(Value::Object(settings)).execute(&mut *c.db).await?;
    c.audit(
        "system.cron_update",
        "cron",
        None,
        None,
        Some(json!({"name":name,"entry":entry})),
    )
    .await?;
    Ok(
        json!({"name":name,"enabled":enabled,"effective_interval":custom.unwrap_or(default),"custom_interval":custom}),
    )
}
