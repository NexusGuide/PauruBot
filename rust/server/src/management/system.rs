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
