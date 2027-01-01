use super::*;
use axum::extract::{FromRequest, Multipart};
use pauru_core::settings;
use serde_json::Map;
const INVALID: Failure = Failure::HttpError(422, "bundle_invalid");
const MAX: usize = 5 * 1024 * 1024;
type Object = Map<String, Value>;

async fn read_file(r: Request<'_>) -> Result<Value> {
    let (headers, bytes) = r.upload.ok_or(INVALID)?;
    let mut req = axum::extract::Request::new(axum::body::Body::from(bytes.clone()));
    *req.headers_mut() = headers.clone();
    let mut form = Multipart::from_request(req, &())
        .await
        .map_err(|_| INVALID)?;
    while let Some(field) = form.next_field().await.map_err(|_| INVALID)? {
        if field.name() == Some("file") && field.file_name().is_some() {
            let bytes = field.bytes().await.map_err(|_| INVALID)?;
            if bytes.len() > MAX {
                return Err(Failure::HttpError(413, "bundle_too_large"));
            }
            let data: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
            if data["format"] != "paurubot-bundle" {
                return Err(INVALID);
            }
            if data
                .get("version")
                .map(|v| v.as_i64().ok_or(INVALID))
                .transpose()?
                .unwrap_or(0)
                > 1
            {
                return Err(Failure::HttpError(422, "bundle_too_new"));
            }
            return Ok(data);
        }
    }
    Err(INVALID)
}
fn items<'a>(data: &'a Value, key: &str) -> Result<&'a [Value]> {
    match data.get(key) {
        None => Ok(&[]),
        Some(Value::Array(rows)) => Ok(rows),
        _ => Err(INVALID),
    }
}
fn string(v: &Value, key: &str, n: usize) -> Result<String> {
    Ok(v[key].as_str().ok_or(INVALID)?.chars().take(n).collect())
}
fn warn(report: &mut Value, message: String) {
    report["warnings"]
        .as_array_mut()
        .unwrap()
        .push(json!(message))
}
fn count(report: &mut Value, kind: &str, table: &str) {
    report[kind][table] = json!(report[kind][table].as_u64().unwrap_or_default() + 1);
}

// Table and column names are static; all file values travel as bound parameters.
// Keep the original row's omitted fields and never copy IDs or owner columns.
async fn put(
    c: &mut Context<'_>,
    report: &mut Value,
    table: &'static str,
    row: Value,
) -> Result<()> {
    let (keys, fields, defaults) = match table {
        "locations" => ("title", "title,flag,sort,is_active", json!({})),
        "categories" => ("title", "title,sort,is_active", json!({})),
        "plans" => (
            "title,location_id",
            "title,description,price,days,data_gb,ip_limit,renewable,sort,is_active,button_style,on_hold,panel_options,username_prefix,addons,delivery,audience,location_id,category_id,panel_id",
            json!({"price":0,"days":30,"data_gb":0,"ip_limit":0,"renewable":true,"sort":0,"is_active":true,"button_style":{},"on_hold":false,"panel_options":{},"addons":{},"delivery":"panel"}),
        ),
        "discount_codes" => (
            "code",
            "code,kind,value,max_discount,min_amount,max_uses,per_customer_limit,first_purchase_only,sticky,is_active,note,plan_ids,account_plan_ids,starts_at,expires_at",
            json!({"value":0,"min_amount":0,"per_customer_limit":1,"first_purchase_only":false,"sticky":false,"is_active":true}),
        ),
        "reseller_groups" => (
            "title",
            "title,discount_percent,min_topup,max_active_services,is_active",
            json!({}),
        ),
        "bot_texts" => ("locale,key", "locale,key,value", json!({})),
        "forced_channels" => ("chat_id", "chat_id,title,url,sort", json!({})),
        "trust_channels" => (
            "chat_id",
            "chat_id,title,url,kinds,is_active,sort",
            json!({}),
        ),
        "log_channels" => ("topic", "topic,chat_id,thread_id", json!({})),
        "support_contacts" => ("title", "title,url,sort", json!({})),
        _ => return Err(INVALID),
    };
    let selected: Object = fields
        .split(',')
        .filter_map(|k| row.get(k).map(|v| (k.to_owned(), v.clone())))
        .collect();
    let value = Value::Object(selected);
    let conditions = keys
        .split(',')
        .map(|k| format!("t.{k} IS NOT DISTINCT FROM src.{k}"))
        .collect::<Vec<_>>()
        .join(" AND ");
    let existing:Option<i64>=sqlx::query_scalar(&format!("SELECT t.id::bigint FROM {table} t,jsonb_populate_record(NULL::{table},$2::jsonb) src WHERE t.shop_id=$1 AND {conditions} ORDER BY t.id LIMIT 1 FOR UPDATE OF t")).bind(c.shop).bind(&value).fetch_optional(&mut *c.db).await.map_err(|_|INVALID)?;
    if let Some(id) = existing {
        let changed = fields
            .split(',')
            .map(|k| format!("to_jsonb(t.{k}) IS DISTINCT FROM to_jsonb(src.{k})"))
            .collect::<Vec<_>>()
            .join(" OR ");
        let sets = fields
            .split(',')
            .map(|k| format!("{k}=src.{k}"))
            .collect::<Vec<_>>()
            .join(",");
        let touch = if table == "plans" {
            ",updated_at=now()"
        } else {
            ""
        };
        let query = format!(
            "UPDATE {table} t SET {sets}{touch} FROM (SELECT (jsonb_populate_record(orig,$3::jsonb)).* FROM {table} orig WHERE orig.id=$2 AND orig.shop_id=$1) src WHERE t.id=$2 AND t.shop_id=$1 AND ({changed})"
        );
        if sqlx::query(&query)
            .bind(c.shop)
            .bind(id)
            .bind(&value)
            .execute(&mut *c.db)
            .await
            .map_err(|_| INVALID)?
            .rows_affected()
            > 0
        {
            count(report, "updated", table)
        }
    } else {
        let (extra, initial) = match table {
            "plans" => (",updated_at", ",now()"),
            "discount_codes" => (",used_count", ",0"),
            _ => ("", ""),
        };
        let query = format!(
            "INSERT INTO {table}(shop_id,created_at,{fields}{extra}) SELECT $1,now(),{fields}{initial} FROM jsonb_populate_record(NULL::{table},$2::jsonb||$3::jsonb)"
        );
        sqlx::query(&query)
            .bind(c.shop)
            .bind(defaults)
            .bind(value)
            .execute(&mut *c.db)
            .await
            .map_err(|_| INVALID)?;
        count(report, "created", table)
    }
    Ok(())
}

async fn names(c: &mut Context<'_>, table: &'static str) -> Result<Value> {
    let key = if table == "panels" { "name" } else { "title" };
    Ok(sqlx::query_scalar(&format!("SELECT coalesce(jsonb_object_agg({key},id ORDER BY id),'{{}}') FROM {table} WHERE shop_id=$1")).bind(c.shop).fetch_one(&mut *c.db).await?)
}

async fn catalog(c: &mut Context<'_>, data: &Value, report: &mut Value) -> Result<(Value, Value)> {
    for table in ["locations", "categories"] {
        for item in items(data, table)? {
            put(c,report,table,json!({"title":string(item,"title",64)?,"sort":item["sort"].as_i64().unwrap_or_default(),"flag":item["flag"],"is_active":item["is_active"]!=false})).await?;
        }
    }
    let locations = names(c, "locations").await?;
    let categories = names(c, "categories").await?;
    for item in items(data, "categories")? {
        if let Some(parent) = item["parent"].as_str().filter(|s| !s.is_empty()) {
            let title = string(item, "title", 64)?;
            let result=sqlx::query("UPDATE categories t SET parent_id=p.id FROM categories p WHERE t.shop_id=$1 AND t.id=$2 AND p.shop_id=$1 AND p.id=$3 AND t.id<>p.id AND p.parent_id IS NULL").bind(c.shop).bind(categories[&title].as_i64()).bind(categories[parent].as_i64()).execute(&mut *c.db).await?;
            if result.rows_affected() == 0 {
                warn(report, format!("category {title}: parent {parent} skipped"))
            }
        }
    }
    let panels = names(c, "panels").await?;
    for item in items(data, "plans")? {
        let mut row = item.clone();
        let title = string(item, "title", 96)?;
        let panel = item["panel"].as_str().unwrap_or_default();
        let location = item["location"].as_str().unwrap_or_default();
        let panel_id = panels[panel].as_i64();
        let location_id = locations[location].as_i64();
        if !panel.is_empty() && panel_id.is_none() {
            warn(report, format!("plan {title}: panel {panel} is not here"))
        }
        if item["delivery"] != "stock" && panel_id.is_none() && location_id.is_none() {
            warn(
                report,
                format!("plan {title}: skipped, no panel or location here"),
            );
            continue;
        }
        let audience = item["audience"].as_str().unwrap_or("all");
        if !matches!(audience, "all" | "customers" | "resellers") {
            return Err(INVALID);
        }
        row["title"] = json!(title);
        row["audience"] = json!(audience);
        row["panel_id"] = json!(panel_id);
        row["location_id"] = json!(location_id);
        row["category_id"] = categories[item["category"].as_str().unwrap_or_default()].clone();
        if panel_id.is_none() {
            row["panel_options"] = json!({})
        }
        put(c, report, "plans", row).await?;
    }
    let plans = names(c, "plans").await?;
    let accounts = names(c, "account_plans").await?;
    for item in items(data, "discount_codes")? {
        let code = string(item, "code", 32)?;
        let mut row = item.clone();
        let mut missing = vec![];
        for (field, key, map) in [
            ("plans", "plan_ids", &plans),
            ("account_plans", "account_plan_ids", &accounts),
        ] {
            let mut ids = vec![];
            for name in items(item, field)? {
                let name = name.as_str().ok_or(INVALID)?;
                if let Some(id) = map[name].as_i64() {
                    ids.push(id)
                } else {
                    missing.push(name)
                }
            }
            row[key] = json!(ids);
        }
        if !missing.is_empty() {
            warn(
                report,
                format!(
                    "discount {code}: target(s) {} are not here; skipped",
                    missing.join(", ")
                ),
            );
            continue;
        }
        let kind = item["kind"].as_str().unwrap_or("percent");
        if !matches!(kind, "percent" | "fixed") {
            return Err(INVALID);
        }
        row["kind"] = json!(kind);
        row["code"] = json!(code);
        for key in ["starts_at", "expires_at"] {
            row[key] = item[key].clone()
        }
        put(c, report, "discount_codes", row).await?;
    }
    Ok((panels, locations))
}

async fn extras(c: &mut Context<'_>, data: &Value, report: &mut Value) -> Result<()> {
    for item in items(data, "reseller_groups")? {
        put(c,report,"reseller_groups",json!({"title":string(item,"title",64)?,"discount_percent":item["discount_percent"].as_i64().unwrap_or_default().clamp(0,100),"min_topup":item["min_topup"].as_i64().unwrap_or_default(),"max_active_services":item["max_active_services"],"is_active":item["is_active"]!=false})).await?;
    }
    for item in items(data, "bot_texts")? {
        let locale = string(item, "locale", 8)?;
        let key = string(item, "key", 64)?;
        let raw = item["value"].as_str().ok_or(INVALID)?;
        let default = pauru_core::messages::catalog("fa")
            .get(&key)
            .map(String::as_str)
            .unwrap_or_default();
        if let Err(Failure::TextProblems(errors)) = messages::validate(&key, raw, default) {
            warn(report, format!("text {locale}/{key}: {}", errors[0]));
            continue;
        }
        put(
            c,
            report,
            "bot_texts",
            json!({"key":key,"locale":locale,"value":raw}),
        )
        .await?;
    }
    for item in items(data, "log_channels")? {
        put(c,report,"log_channels",json!({"topic":string(item,"topic",32)?,"chat_id":item["chat_id"].as_i64().ok_or(INVALID)?,"thread_id":item["thread_id"]})).await?;
    }
    for table in ["support_contacts", "forced_channels", "trust_channels"] {
        for item in items(data, table)? {
            let url: String = item["url"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .chars()
                .take(255)
                .collect();
            let safe = url.starts_with("https://") || url.starts_with("tg://");
            let mut row = json!({"url":url,"sort":item["sort"].as_i64().unwrap_or_default()});
            if table == "support_contacts" {
                let title = string(item, "title", 64)?;
                if !safe {
                    warn(
                        report,
                        format!("support contact {title}: invalid url skipped"),
                    );
                    continue;
                }
                row["title"] = json!(title)
            } else {
                row["title"] = json!(
                    item["title"]
                        .as_str()
                        .unwrap_or_default()
                        .chars()
                        .take(96)
                        .collect::<String>()
                );
                let label = if table == "forced_channels" {
                    let chat = string(item, "chat_id", 64)?;
                    row["chat_id"] = json!(chat);
                    format!("forced channel {chat}")
                } else {
                    let chat = item["chat_id"].as_i64().ok_or(INVALID)?;
                    let kinds = items(item, "kinds")?
                        .iter()
                        .filter_map(Value::as_str)
                        .filter(|k| {
                            matches!(
                                *k,
                                "purchase"
                                    | "renew"
                                    | "trial"
                                    | "upgrade"
                                    | "extra_volume"
                                    | "extra_days"
                                    | "move"
                            )
                        })
                        .collect::<Vec<_>>();
                    if kinds.is_empty() {
                        warn(
                            report,
                            format!("trust channel {chat}: no report kinds, skipped"),
                        );
                        continue;
                    }
                    row["chat_id"] = json!(chat);
                    row["kinds"] = json!(kinds);
                    row["is_active"] = json!(item["is_active"] != false);
                    format!("trust channel {chat}")
                };
                if !safe && settings::truthy(&item["url"]) {
                    warn(report, format!("{label}: unsafe url skipped"));
                    continue;
                }
            }
            put(c, report, table, row).await?;
        }
    }
    Ok(())
}

async fn configure(
    c: &mut Context<'_>,
    data: &Value,
    report: &mut Value,
    panels: Value,
    locations: Value,
) -> Result<()> {
    let mut clean = Object::new();
    let empty = Object::new();
    for (key, value) in data
        .get("settings")
        .map(|v| v.as_object().ok_or(INVALID))
        .transpose()?
        .unwrap_or(&empty)
    {
        let Some(spec) = settings::spec(key).filter(|s| {
            !s.secret
                && s.group != "backups"
                && !matches!(
                    key.as_str(),
                    "trial_panel_id"
                        | "custom_panel_id"
                        | "custom_location_id"
                        | "trial_panel_ids"
                        | "service_import_panel_ids"
                )
        }) else {
            warn(report, format!("setting {key}: ignored"));
            continue;
        };
        match spec.kind.as_str() {
            "bool" if value.is_boolean() => {}
            "float" if value.is_number() => {}
            "int" => settings::validate_number(key, value.as_i64().ok_or(INVALID)?.into())
                .map_err(|_| INVALID)?,
            "str" => {
                settings::validate_text(key, value.as_str().ok_or(INVALID)?).map_err(|_| INVALID)?
            }
            "list" if value.is_array() => {
                settings::validate_collection(key, &value.to_string()).map_err(|_| INVALID)?
            }
            "dict" if value.is_object() => {
                settings::validate_collection(key, &value.to_string()).map_err(|_| INVALID)?
            }
            _ => return Err(INVALID),
        }
        clean.insert(key.clone(), value.clone());
    }
    for (key, value) in data
        .get("setting_refs")
        .map(|v| v.as_object().ok_or(INVALID))
        .transpose()?
        .unwrap_or(&empty)
    {
        if matches!(key.as_str(), "trial_panel_ids" | "service_import_panel_ids")
            && let Some(names) = value.as_array()
        {
            let ids = names
                .iter()
                .filter_map(Value::as_str)
                .filter_map(|name| panels[name].as_i64())
                .collect::<Vec<_>>();
            if ids.is_empty() {
                warn(report, format!("setting {key}: no panels are here"))
            } else {
                clean.insert(key.clone(), json!(ids));
            }
            continue;
        }
        let name = value.as_str().unwrap_or_default();
        let target = match key.as_str() {
            "trial_panel_id" | "custom_panel_id" => panels.get(name),
            "custom_location_id" => locations.get(name),
            _ => None,
        };
        if let Some(id) = target {
            clean.insert(key.clone(), id.clone());
        } else {
            warn(report, format!("setting {key}: {name} is not here"))
        }
    }
    if clean.is_empty() {
        return Ok(());
    }
    let current = foxima::loaded(c).await?;
    if clean.get("card_sms_enabled") == Some(&Value::Bool(true))
        && !current.get("card_sms_secret").is_some_and(settings::truthy)
    {
        return Err(Failure::HttpError(422, "card_sms_secret_required"));
    }
    if clean.keys().any(|k| k.starts_with("tonpay_custom_"))
        && clean
            .get("tonpay_custom_enabled")
            .or(current.get("tonpay_custom_enabled"))
            == Some(&Value::Bool(true))
    {
        let mut merged = current;
        merged.extend(clean.clone());
        tonpay(&merged)?;
    }
    for (key, value) in &clean {
        sqlx::query("INSERT INTO shop_settings(shop_id,key,value) VALUES($1,$2,$3) ON CONFLICT(shop_id,key) DO UPDATE SET value=excluded.value").bind(c.shop).bind(key).bind(value).execute(&mut *c.db).await?;
    }
    report["updated"]["settings"] = json!(clean.len());
    Ok(())
}

pub(super) async fn apply(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let dry = r
        .query
        .get("dry_run")
        .map(|s| settings::boolean(s).ok_or(Failure::Invalid(vec!["dry_run"])))
        .transpose()?
        .unwrap_or(true);
    let data = read_file(r).await?;
    let mut report = json!({"dry_run":dry,"created":{},"updated":{},"warnings":[]});
    sqlx::query("SAVEPOINT bundle_import")
        .execute(&mut *c.db)
        .await?;
    sqlx::query("UPDATE shops SET updated_at=now() WHERE id=$1")
        .bind(c.shop)
        .execute(&mut *c.db)
        .await?;
    let (panels, locations) = catalog(c, &data, &mut report).await?;
    extras(c, &data, &mut report).await?;
    configure(c, &data, &mut report, panels, locations).await?;
    if dry {
        sqlx::query("ROLLBACK TO SAVEPOINT bundle_import")
            .execute(&mut *c.db)
            .await?;
    } else {
        c.audit(
            "bundle.import",
            "shop",
            None,
            None,
            Some(json!({"created":report["created"],"updated":report["updated"]})),
        )
        .await?;
    }
    sqlx::query("RELEASE SAVEPOINT bundle_import")
        .execute(&mut *c.db)
        .await?;
    Ok(report)
}

fn tonpay(cfg: &Object) -> Result<()> {
    let get = |key: &str| {
        cfg.get(key)
            .or_else(|| settings::spec(key).map(|s| &s.default))
            .unwrap_or(&Value::Null)
    };
    if get("tonpay_custom_confirm_enabled") != true {
        return Err(Failure::HttpError(
            422,
            "tonpay_custom_confirmation_required",
        ));
    }
    let invalid = Failure::HttpError(422, "tonpay_custom_configuration_invalid");
    let num = |key: &str| get(key).as_i64().unwrap_or_default();
    let epoch = get("tonpay_custom_credential_epoch")
        .as_str()
        .unwrap_or_default();
    let ttl = num("payment_expire_minutes");
    if get("tonpay_custom_policy_approved") != true
        || !(16..=64).contains(&epoch.len())
        || !epoch
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        || !(1..=43200).contains(&ttl)
        || ttl * 60 <= num("tonpay_custom_receipt_wait")
        || [
            "tonpay_custom_receipt_wait",
            "tonpay_custom_card_cooldown",
            "tonpay_custom_review_window",
        ]
        .iter()
        .any(|k| !(1..=2592000).contains(&num(k)))
        || num("min_topup") < 1
        || num("min_topup") > num("max_topup")
        || num("max_topup") >= 1_000_000_000_000_000_000
    {
        return Err(invalid);
    }
    let key = get("tonpay_custom_api_key");
    let api = if let Some(token) = key["enc"].as_str() {
        zeroize::Zeroizing::new(
            stock::secret_cipher(b"payment")?
                .decrypt(token)
                .map_err(|_| Failure::Unavailable)?,
        )
    } else {
        zeroize::Zeroizing::new(key.as_str().unwrap_or_default().as_bytes().to_vec())
    };
    if api.iter().all(u8::is_ascii_whitespace) {
        return Err(invalid);
    }
    let callback = format!(
        "{}/api/pay/tonpay-custom",
        std::env::var("PUBLIC_URL").unwrap_or_default()
    );
    let Ok(url) = reqwest::Url::parse(&callback) else {
        return Err(invalid);
    };
    let host = url.host_str().unwrap_or_default().trim_end_matches('.');
    if callback.len() > 2048
        || callback
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || ch == '\\')
        || url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port() == Some(0)
        || url.fragment().is_some()
        || !host.contains('.')
        || [".localhost", ".local", ".internal", ".test", ".invalid"]
            .iter()
            .any(|v| host.ends_with(v))
        || host.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| {
            ip.is_private()
                || ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.is_documentation()
                || ip.octets()[0] == 0
                || ip.octets()[0] >= 240
                || ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1])
        })
    {
        return Err(invalid);
    }
    Ok(())
}
