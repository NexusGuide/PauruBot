use super::*;
use std::collections::HashSet;
static SCHEMA: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../partner_schema.json")).expect("partner schema")
});
pub(super) fn project(row: &mut Value, kind: &str) {
    if let Some(o) = row.as_object_mut() {
        o.retain(|key, _| {
            SCHEMA[kind].get(key).is_some()
                || match kind {
                    "config" => matches!(
                        key.as_str(),
                        "shop_id" | "customer_id" | "preset_id" | "payout_destination"
                    ),
                    "binding" => matches!(
                        key.as_str(),
                        "id" | "parent_panel_id"
                            | "child_panel_id"
                            | "provision_mode"
                            | "panel_admin_username"
                            | "role_id"
                            | "data_limit_bytes"
                            | "max_users"
                    ),
                    _ => key == "id",
                }
        });
    }
    if kind == "binding" {
        row["panel_name"] = json!("")
    }
}
fn normalize(kind: &str, b: &Value, old: &Value) -> Result<Value> {
    let mut out = json!({});
    let err = || invalid("body");
    for (k, rule) in SCHEMA[kind].as_object().unwrap() {
        let mut v = b.get(k).unwrap_or(&rule["default"]).clone();
        if v.is_null() {
            if kind != "preset" {
                continue;
            }
            if k != "renewal_commission_percent" {
                return Err(err());
            }
        } else {
            let ok = match rule["type"].as_str() {
                Some("integer") => v.as_i64().is_some_and(|n| {
                    n >= rule["minimum"].as_i64().unwrap_or(0)
                        && n <= rule["maximum"].as_i64().unwrap_or(
                            if matches!(k.as_str(), "max_active_services" | "daily_gb_cap") {
                                i32::MAX as i64
                            } else {
                                i64::MAX
                            },
                        )
                }),
                Some("string") => v.as_str().is_some_and(|s| {
                    !s.contains('\0')
                        && s.trim().chars().count()
                            >= rule["minLength"].as_u64().unwrap_or(0) as usize
                        && s.chars().count() <= rule["maxLength"].as_u64().unwrap_or(65536) as usize
                        && rule["enum"].as_array().is_none_or(|a| a.contains(&v))
                }),
                Some("boolean") => v.is_boolean(),
                Some("object") => v.is_object(),
                Some("array") => v.is_array(),
                _ => false,
            };
            if !ok {
                return Err(err());
            }
        }
        match k.as_str() {
            "name" | "description" | "watermark_text" => v = json!(v.as_str().unwrap().trim()),
            "feature_overrides" if !v.as_object().unwrap().values().all(Value::is_boolean) => {
                return Err(err());
            }
            "panels" if !v.as_array().unwrap().iter().all(Value::is_object) => return Err(err()),
            "allowed_gateways" | "allowed_group_ids" => {
                let mut ids = vec![];
                let mut seen = HashSet::new();
                for x in v.as_array().unwrap() {
                    let id = x.as_str().ok_or_else(err)?.trim();
                    if id.is_empty() {
                        continue;
                    }
                    if k == "allowed_gateways" {
                        let id = id.to_lowercase();
                        if id != "card" && seen.insert(id.clone()) {
                            ids.push(id)
                        }
                    } else {
                        ids.push(id.to_owned())
                    }
                }
                v = json!(ids)
            }
            "commission_tiers" => {
                let mut tiers = vec![];
                for row in v.as_array().unwrap() {
                    if !row.is_object() {
                        return Err(err());
                    }
                    let n = |k: &str| {
                        row.get(k).map_or(Some(0), |n| {
                            n.as_i64().or_else(|| n.as_str()?.trim().parse().ok())
                        })
                    };
                    if let (Some(min), Some(pct)) = (n("min_sales"), n("percent")) {
                        tiers.push(json!({"min_sales":min.max(0),"percent":pct.clamp(0,100)}))
                    }
                }
                tiers.sort_by_key(|v| v["min_sales"].as_i64());
                v = json!(tiers)
            }
            _ => (),
        }
        out[k] = v;
    }
    if kind == "config"
        && (out.get("gateway_overrides").is_some() || out.get("allowed_gateways").is_some())
    {
        let mut clean = json!({});
        let allowed = out
            .get("allowed_gateways")
            .unwrap_or(&old["allowed_gateways"]);
        for (g, items) in out
            .get("gateway_overrides")
            .unwrap_or(&old["gateway_overrides"])
            .as_object()
            .into_iter()
            .flatten()
        {
            let name = g.trim().to_lowercase();
            if name == "card"
                || !allowed
                    .as_array()
                    .is_some_and(|a| a.iter().any(|v| v == &name))
            {
                continue;
            }
            for (key, value) in items.as_object().ok_or_else(err)? {
                let key = key.trim();
                let val = value.as_str().ok_or_else(err)?.trim();
                if !val.is_empty()
                    && SCHEMA["gateways"][&name]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|v| v == key))
                {
                    clean[&name][key] = json!(val.chars().take(512).collect::<String>())
                }
            }
        }
        out["gateway_overrides"] = clean;
    }
    Ok(out)
}

// Only embedded schema keys reach SQL identifiers. Values always use bound JSON.
async fn store(
    c: &mut Context<'_>,
    kind: &str,
    table: &str,
    id: Option<i64>,
    v: &Value,
) -> Result<Value> {
    let cols: Vec<_> = v.as_object().unwrap().keys().map(String::as_str).collect();
    let select = cols
        .iter()
        .map(|k| format!("x.{k}"))
        .collect::<Vec<_>>()
        .join(",");
    let cols = cols.join(",");
    let sql = if id.is_some() {
        format!(
            "UPDATE {table} AS t SET ({cols})=ROW({select}),updated_at=now() FROM jsonb_populate_record(NULL::{table},$1) x WHERE t.id=$2 RETURNING to_jsonb(t)"
        )
    } else {
        format!(
            "INSERT INTO {table} AS t(parent_shop_id,created_at,updated_at,{cols}) SELECT $2,now(),now(),{select} FROM jsonb_populate_record(NULL::{table},$1) x RETURNING to_jsonb(t)"
        )
    };
    let mut row = sqlx::query_scalar::<_, Value>(&sql)
        .bind(v)
        .bind(id.unwrap_or(c.shop))
        .fetch_one(&mut *c.db)
        .await
        .map_err(|e| {
            if e.as_database_error()
                .is_some_and(|e| e.is_unique_violation())
            {
                Failure::Conflict("preset_exists")
            } else {
                Failure::Unavailable
            }
        })?;
    project(&mut row, kind);
    Ok(row)
}
async fn presets(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    if r.op == Presets {
        let mut items = sqlx::query_scalar::<_, Value>(
            "SELECT to_jsonb(p) FROM partner_presets p WHERE parent_shop_id=$1 ORDER BY id DESC",
        )
        .bind(c.shop)
        .fetch_all(&mut *c.db)
        .await?;
        for item in &mut items {
            project(item, "preset")
        }
        return Ok(json!({"items":items}));
    }
    if let Some(id) = r.id {
        sqlx::query("SELECT id FROM partner_presets WHERE parent_shop_id=$1 AND id=$2 FOR UPDATE")
            .bind(c.shop)
            .bind(id)
            .fetch_optional(&mut *c.db)
            .await?
            .ok_or(Failure::PartnerMissing("preset_not_found"))?;
        if r.op == DeletePreset {
            sqlx::query("DELETE FROM partner_presets WHERE parent_shop_id=$1 AND id=$2")
                .bind(c.shop)
                .bind(id)
                .execute(&mut *c.db)
                .await?;
            c.audit(
                "partner_preset.delete",
                "partner_preset",
                Some(id),
                None,
                None,
            )
            .await?;
            return Ok(json!({"deleted":true}));
        }
    }
    let data = normalize("preset", r.body, &Value::Null)?;
    let row = store(c, "preset", "partner_presets", r.id, &data).await?;
    c.audit(
        if r.id.is_some() {
            "partner_preset.update"
        } else {
            "partner_preset.create"
        },
        "partner_preset",
        row["id"].as_i64(),
        None,
        Some(json!({"name":row["name"]})),
    )
    .await?;
    Ok(json!({"preset":row}))
}
async fn enforce(c: &mut Context<'_>, shop: i64) -> Result<u64> {
    let q=sqlx::query("WITH prices AS (
 SELECT p.id,p.price,p.days,p.data_gb,b.is_active,c.allow_unlimited_gb,c.allow_unlimited_days,
 CASE WHEN p.data_gb=0 THEN c.min_unlimited_gb_price ELSE p.data_gb::numeric*greatest(0,coalesce(b.min_price_per_gb_override,c.min_price_per_gb)) END +
 CASE WHEN p.days=0 THEN c.min_unlimited_days_price ELSE p.days::numeric*greatest(0,coalesce(b.min_price_per_day_override,c.min_price_per_day)) END AS floor
 FROM plans p JOIN partner_bot_configs c ON c.shop_id=p.shop_id AND c.parent_shop_id=$1
 LEFT JOIN LATERAL (SELECT * FROM partner_panel_bindings WHERE shop_id=p.shop_id AND p.panel_id IN (child_panel_id,parent_panel_id) ORDER BY id DESC LIMIT 1)b ON true
 WHERE p.shop_id=$2 AND p.is_active)
 UPDATE plans p SET is_active=false,updated_at=now() FROM prices t WHERE p.id=t.id AND
 (t.is_active=false OR t.days<0 OR t.data_gb<0 OR (t.days=0 AND NOT t.allow_unlimited_days) OR (t.data_gb=0 AND NOT t.allow_unlimited_gb) OR t.price<t.floor)").bind(c.shop).bind(shop).execute(&mut *c.db).await?;
    Ok(q.rows_affected())
}
pub(super) async fn execute(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    if matches!(r.op, Presets | CreatePreset | UpdatePreset | DeletePreset) {
        return presets(c, r).await;
    }
    let shop = r.id.ok_or(Failure::NotFound)?;
    let mut cfg=sqlx::query_scalar::<_,Value>("SELECT to_jsonb(p) FROM partner_bot_configs p JOIN shops s ON s.id=p.shop_id WHERE p.parent_shop_id=$1 AND p.shop_id=$2 AND s.parent_id=$1 FOR UPDATE OF p").bind(c.shop).bind(shop).fetch_optional(&mut *c.db).await?.ok_or(Failure::PartnerMissing("partner_bot_not_found"))?;
    if r.op == EditPartner {
        let data = normalize("config", r.body, &cfg)?;
        let keys = data.as_object().unwrap().keys().collect::<Vec<_>>();
        if !keys.is_empty() {
            cfg = store(
                c,
                "config",
                "partner_bot_configs",
                cfg["id"].as_i64(),
                &data,
            )
            .await?
        } else {
            project(&mut cfg, "config")
        }
        let count = enforce(c, shop).await?;
        c.audit(
            "partner_bot.update",
            "shop",
            Some(shop),
            None,
            Some(json!({"keys":keys,"paused_plans":count})),
        )
        .await?;
        return Ok(json!({"config":cfg,"paused_plans":count}));
    }
    let id = r.binding.ok_or(Failure::NotFound)?;
    let mut row=sqlx::query_scalar::<_,Value>("SELECT to_jsonb(b) FROM partner_panel_bindings b JOIN panels p ON p.id=b.parent_panel_id AND p.shop_id=$3 WHERE b.shop_id=$1 AND b.id=$2 FOR UPDATE OF b").bind(shop).bind(id).bind(c.shop).fetch_optional(&mut *c.db).await?.ok_or(Failure::PartnerMissing("binding_not_found"))?;
    if r.op == Quota {
        let number = |k: &'static str| {
            if r.body[k].is_null() {
                Ok(None)
            } else {
                r.body[k]
                    .as_i64()
                    .filter(|v| *v >= 0)
                    .map(Some)
                    .ok_or_else(|| invalid(k))
            }
        };
        let max = number("max_users")?;
        if max.is_some_and(|n| n > i32::MAX as i64) {
            return Err(invalid("max_users"));
        }
        let out=sqlx::query_scalar::<_,Value>("UPDATE partner_panel_bindings SET data_limit_bytes=coalesce($3::bigint,data_limit_bytes),max_users=nullif(coalesce($4::bigint,max_users),0),updated_at=now() WHERE id=$1 AND shop_id=$2 RETURNING jsonb_build_object('id',id,'data_limit_bytes',data_limit_bytes,'max_users',max_users)").bind(id).bind(shop).bind(number("data_limit_bytes")?).bind(max).fetch_one(&mut *c.db).await?;
        c.audit(
            "partner_bot.quota_bump",
            "partner_panel_binding",
            Some(id),
            None,
            Some(out.clone()),
        )
        .await?;
        return Ok(out);
    }
    let data = normalize("binding", r.body, &row)?;
    if let (Some(groups), Some(panel)) = (
        data.get("allowed_group_ids"),
        row["child_panel_id"].as_i64(),
    ) {
        sqlx::query("UPDATE panels SET options=jsonb_set(coalesce(options::jsonb,'{}'::jsonb),'{allowed_group_ids}',$3::jsonb),updated_at=now() WHERE id=$1 AND shop_id=$2 RETURNING id").bind(panel).bind(shop).bind(groups).fetch_optional(&mut *c.db).await?.ok_or(Failure::NotFound)?;
    }
    if data.as_object().unwrap().is_empty() {
        project(&mut row, "binding")
    } else {
        row = store(c, "binding", "partner_panel_bindings", Some(id), &data).await?
    }
    let count = enforce(c, shop).await?;
    c.audit(
        "partner_bot.binding",
        "partner_panel_binding",
        Some(id),
        None,
        Some(data),
    )
    .await?;
    Ok(json!({"binding":row,"paused_plans":count}))
}
