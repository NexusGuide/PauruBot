//! Shop-wide operations. Projections exclude inventory payloads and encrypted credentials.
use super::*;
use pauru_core::settings::{CATALOG, account_layout, spec, truthy};
use serde_json::Map;

pub(super) async fn loaded(ctx: &mut Context<'_>) -> Result<Map<String, Value>> {
    let rows=sqlx::query_as::<_,(String,Value)>("SELECT key,value FROM shop_settings WHERE shop_id=$1 AND key NOT IN ('install_app','install_admin')").bind(ctx.shop).fetch_all(&mut *ctx.db).await?;
    let mut data: Map<String, Value> = rows.into_iter().collect();
    // Follow dedicated bots only, stopping at the first shop that owns its language list.
    let inherited=sqlx::query_scalar::<_,Value>("WITH RECURSIVE chain AS (
 SELECT id,parent_id,own_mode,own_account_id,ARRAY[id] AS visited FROM shops WHERE id=$1
 UNION ALL SELECT p.id,p.parent_id,p.own_mode,p.own_account_id,c.visited||p.id
 FROM chain c JOIN shops p ON p.id=c.parent_id WHERE (c.own_account_id IS NOT NULL OR c.own_mode='partner_panels') AND NOT p.id=ANY(c.visited))
 SELECT COALESCE(s.value::jsonb,'[\"fa\",\"en\"]'::jsonb) FROM chain c LEFT JOIN shop_settings s ON s.shop_id=c.id AND s.key='languages'
 WHERE c.id<>$1 ORDER BY cardinality(visited) DESC LIMIT 1").bind(ctx.shop).fetch_optional(&mut *ctx.db).await?;
    if let Some(v) = inherited {
        data.insert("languages".into(), v);
    }
    Ok(data)
}

pub(super) async fn export(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let appearance = match r
        .query
        .get("appearance")
        .map(|v| v.to_ascii_lowercase())
        .as_deref()
    {
        Some("true" | "1" | "yes" | "on" | "y" | "t") => true,
        None | Some("false" | "0" | "no" | "off" | "n" | "f") => false,
        _ => return Err(Failure::Invalid(vec!["appearance"])),
    };
    let mut data = loaded(c).await?;
    let mut settings = Map::new();
    for s in &CATALOG.specs {
        let key = s.key.as_str();
        if s.secret
            || matches!(s.group.as_str(), "backups" | "own" | "resale")
            || key.starts_with("tonpay_custom_")
            || matches!(
                key,
                "trial_generation"
                    | "trial_panel_id"
                    | "trial_panel_ids"
                    | "custom_panel_id"
                    | "custom_location_id"
                    | "service_import_panel_ids"
                    | "guest_plan_ids"
                    | "start_media"
                    | "app_cache_chat_id"
            )
        {
            continue;
        }
        if appearance
            && !matches!(
                key,
                "menu_layout"
                    | "button_styles"
                    | "button_looks"
                    | "premium_emoji_enabled"
                    | "premium_emojis"
                    | "menu_mode"
                    | "menu_cleanup"
            )
        {
            continue;
        }
        settings.insert(
            key.to_owned(),
            data.remove(key).unwrap_or_else(|| s.default.clone()),
        );
    }
    let texts:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('locale',locale,'key',key,'value',value) FROM bot_texts WHERE shop_id=$1 ORDER BY key,locale").bind(c.shop).fetch_all(&mut *c.db).await?;
    c.audit("settings.export", "shop", Some(c.shop), None, None)
        .await?;
    Ok(json!({"format":"paurubot-settings","version":1,"settings":settings,"texts":texts}))
}

pub(super) async fn settings(
    ctx: &mut Context<'_>,
    op: Op,
    off: &Map<String, Value>,
) -> Result<Value> {
    let mut data = loaded(ctx).await?;
    data.extend(off.clone());
    let mut groups = Map::new();
    let mut values = Map::new();
    for s in &CATALOG.specs {
        if matches!(s.group.as_str(), "backups" | "own") {
            continue;
        }
        let mut v = data.remove(&s.key).unwrap_or_else(|| s.default.clone());
        if op == FxSettings {
            if !CATALOG.foxima.contains(&s.key) {
                continue;
            }
            if s.secret && truthy(&v) {
                v = json!("••••••••")
            }
            if s.key == "account_keyboard_layout" {
                v = account_layout(&v)
            }
            values.insert(s.key.clone(), v);
            continue;
        }
        if s.secret {
            v = json!({"set":truthy(&v)})
        }
        if s.key == "ticket_body_max" {
            v = json!(
                v.as_i64()
                    .or_else(|| v.as_str()?.parse().ok())
                    .unwrap_or(3500)
                    .min(3500)
            )
        }
        groups
            .entry(&s.group)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or(Failure::Unavailable)?
            .push(json!({"key":s.key,"type":s.kind,"secret":s.secret,"value":v}));
    }
    if op == Settings {
        return Ok(json!({"groups":groups}));
    }
    for key in &CATALOG.foxima {
        if spec(key).is_none() {
            values.insert(key.clone(), Value::Null);
        }
    }
    let mut out = CATALOG.metadata.clone();
    out["values"] = Value::Object(values);
    Ok(out)
}

pub(super) async fn read(ctx: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let select = match r.op {
        Files => {
            "SELECT id,panel_id,target_key,filename_template,extension,caption_template,is_active FROM config_file_rules WHERE shop_id=$1 ORDER BY id DESC"
        }
        Shelves => {
            "SELECT s.id,s.name,s.source_panel_id,s.description,s.is_active,count(i.id) FILTER(WHERE i.status='available') available,count(i.id) FILTER(WHERE i.status='delivered') delivered FROM national_shelves s LEFT JOIN national_shelf_items i ON s.id=i.shelf_id AND i.shop_id=$1 WHERE s.shop_id=$1 GROUP BY s.id ORDER BY s.id DESC"
        }
        Overrides => {
            "SELECT id,customer_id,panel_id,max_trials,blocked,note FROM test_account_user_overrides WHERE shop_id=$1 ORDER BY id DESC"
        }
        Media => {
            "SELECT section_id,media_type,file_id,caption,is_active FROM section_media WHERE shop_id=$1"
        }
        Cards => {
            "SELECT id,card_number,customer_id,rule_kind,note FROM card_access_rules WHERE shop_id=$1 ORDER BY id DESC"
        }
        Telemetry => {
            "SELECT id,kind,action,screen,customer_id,detail,created_at FROM client_telemetry_events WHERE shop_id=$1 ORDER BY id DESC LIMIT 100"
        }
        Deposits => {
            "SELECT id,amount_rial,text,created_at FROM card_sms_deposits WHERE shop_id=$1 AND status='pending' ORDER BY id DESC LIMIT 100"
        }
        Disputes => {
            "SELECT id,service_id,customer_id,province,operators,category,message,status,staff_reply,created_at FROM service_disputes WHERE shop_id=$1 AND ($2='all' OR status=$2) ORDER BY id DESC LIMIT 200"
        }
        Tronado => {
            "SELECT id,payment_id,dispute_id,event_id,status,created_at FROM tronado_dispute_events WHERE shop_id=$1 ORDER BY id DESC LIMIT 100"
        }
        TrustQueue => {
            "SELECT id,event_kind,status,left(text,240) AS text,created_at FROM public_trust_queue WHERE shop_id=$1 ORDER BY id DESC LIMIT 100"
        }
        _ => return Err(Failure::Unavailable),
    };
    let sql = format!("SELECT to_jsonb(t) FROM ({select}) t");
    let mut query = sqlx::query_scalar::<_, Value>(&sql).bind(ctx.shop);
    if r.op == Disputes {
        query = query.bind(r.status.unwrap_or("open"))
    }
    let mut items = query.fetch_all(&mut *ctx.db).await?;
    for v in &mut items {
        timestamps::row(v);
        if r.op == Disputes && v["operators"].is_null() {
            v["operators"] = json!([])
        }
    }
    match r.op {
        Media => {
            let mut map = Map::new();
            for v in items {
                map.insert(
                    v["section_id"].as_str().ok_or(Failure::Unavailable)?.into(),
                    v,
                );
            }
            Ok(json!({"sections":CATALOG.metadata["media_sections"],"items":map}))
        }
        Shelves => {
            let maps=sqlx::query_scalar::<_,Value>("SELECT to_jsonb(t) FROM (SELECT id,shelf_id,source_panel_id,category_id,category_name FROM national_shelf_maps WHERE shop_id=$1) t").bind(ctx.shop).fetch_all(&mut *ctx.db).await?;
            Ok(json!({"shelves":items,"maps":maps}))
        }
        _ => Ok(json!({"items":items})),
    }
}
fn invalid(k: &'static str) -> Failure {
    Failure::Invalid(vec![k])
}
fn string<'a>(b: &'a Value, k: &'static str, default: &'a str, max: usize) -> Result<&'a str> {
    let v = match b.get(k) {
        None => default,
        Some(v) => v.as_str().ok_or_else(|| invalid(k))?,
    };
    if v.chars().count() > max || v.contains('\0') {
        return Err(invalid(k));
    }
    Ok(v)
}
fn fallback<'a>(v: &'a str, default: &'a str) -> &'a str {
    if v.is_empty() { default } else { v }
}
fn flag(b: &Value, k: &'static str, default: bool) -> Result<bool> {
    b.get(k)
        .map_or(Ok(default), |v| v.as_bool().ok_or_else(|| invalid(k)))
}
async fn reference(
    ctx: &mut Context<'_>,
    b: &Value,
    k: &'static str,
    table: &'static str,
) -> Result<Option<i64>> {
    if b[k].is_null() {
        return Ok(None);
    }
    let id = b[k].as_i64().ok_or_else(|| invalid(k))?;
    ctx.owned(table, id).await?;
    Ok(Some(id))
}
pub(super) async fn write(ctx: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let shop = ctx.shop;
    let b = r.body;
    let id = r.id.unwrap_or_default();
    let section = r.set_id.unwrap_or_default();
    let s = |k, d, m| string(b, k, d, m);
    let active = || flag(b, "is_active", true);
    let (entity, new_id) = match r.op {
        DeleteCard | DeleteFile | DeleteOverride | DeleteMedia => {
            let (table, entity) = match r.op {
                DeleteCard => ("card_access_rules", "card_rule"),
                DeleteFile => ("config_file_rules", "file_rule"),
                DeleteOverride => ("test_account_user_overrides", "test_override"),
                _ => ("section_media", "section_media"),
            };
            let column = if r.op == DeleteMedia {
                "section_id"
            } else {
                "id"
            };
            let sql = format!("DELETE FROM {table} WHERE shop_id=$1 AND {column}=$2 RETURNING id");
            let q = sqlx::query_scalar::<_, i64>(&sql).bind(shop);
            let removed = if r.op == DeleteMedia {
                q.bind(section)
            } else {
                q.bind(id)
            }
            .fetch_optional(&mut *ctx.db)
            .await?
            .ok_or(Failure::NotFound)?;
            ctx.audit(
                &format!("{entity}.delete"),
                entity,
                Some(removed),
                None,
                None,
            )
            .await?;
            return Ok(json!({"deleted":if r.op==DeleteMedia{json!(section)}else{json!(removed)}}));
        }
        AddFile => {
            let panel = reference(ctx, b, "panel_id", "panels").await?;
            let result=sqlx::query_scalar("INSERT INTO config_file_rules(shop_id,panel_id,target_key,filename_template,extension,caption_template,is_active,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,$7,now(),now()) RETURNING id")
 .bind(shop).bind(panel).bind(fallback(s("target_key","*",160)?.trim(),"*")).bind(fallback(s("filename_template","{username}",160)?.trim(),"{username}")).bind(fallback(s("extension","txt",16)?.trim().trim_start_matches('.'),"txt")).bind(s("caption_template","",2000)?).bind(active()?).fetch_one(&mut *ctx.db).await?;
            ("file_rule", result)
        }
        AddShelf => {
            let panel = reference(ctx, b, "source_panel_id", "panels").await?;
            let name = s("name", "", 120)?.trim();
            if name.is_empty() {
                return Err(invalid("name"));
            }
            let result=sqlx::query_scalar("INSERT INTO national_shelves(shop_id,name,source_panel_id,description,is_active,created_at,updated_at) VALUES($1,$2,$3,$4,$5,now(),now()) ON CONFLICT(shop_id,name) DO NOTHING RETURNING id")
 .bind(shop).bind(name).bind(panel).bind(s("description","",300)?.trim()).bind(active()?).fetch_optional(&mut *ctx.db).await?.ok_or(Failure::Conflict("shelf_exists"))?;
            ("national_shelf", result)
        }
        AddMap => {
            let shelf = reference(ctx, b, "shelf_id", "national_shelves")
                .await?
                .ok_or_else(|| invalid("shelf_id"))?;
            let panel = reference(ctx, b, "source_panel_id", "panels").await?;
            let category = reference(ctx, b, "category_id", "categories").await?;
            let result=sqlx::query_scalar("INSERT INTO national_shelf_maps(shop_id,shelf_id,source_panel_id,category_id,category_name,created_at) VALUES($1,$2,$3,$4,$5,now()) RETURNING id")
 .bind(shop).bind(shelf).bind(panel).bind(category).bind(s("category_name","",120)?.trim()).fetch_one(&mut *ctx.db).await?;
            ("shelf_map", result)
        }
        AddItems => {
            ctx.owned("national_shelves", id).await?;
            let items = b["payloads"]
                .as_array()
                .filter(|a| (1..=500).contains(&a.len()))
                .ok_or_else(|| invalid("payloads"))?;
            let mut lines = Vec::new();
            for v in items {
                let line = v
                    .as_str()
                    .filter(|v| !v.contains('\0'))
                    .ok_or_else(|| invalid("payloads"))?
                    .trim();
                if !line.is_empty() {
                    lines.push(line)
                }
            }
            let added=sqlx::query("INSERT INTO national_shelf_items(shop_id,shelf_id,payload,label,status,created_at,updated_at) SELECT $1,$2,line,$3,'available',now(),now() FROM unnest($4::text[]) line")
 .bind(shop).bind(id).bind(s("label","",160)?.trim()).bind(&lines).execute(&mut *ctx.db).await?.rows_affected();
            ctx.audit(
                "national_shelf.stock",
                "national_shelf",
                Some(id),
                None,
                Some(json!({"added":added})),
            )
            .await?;
            return Ok(json!({"added":added}));
        }
        SetMedia => {
            if !CATALOG.metadata["media_sections"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == section))
            {
                return Err(Failure::Rule("unknown_section"));
            }
            let kind = s("media_type", "photo", 24)?;
            if !matches!(kind, "photo" | "animation" | "sticker" | "video") {
                return Err(invalid("media_type"));
            }
            let file = s("file_id", "", 255)?.trim();
            if file.is_empty() {
                return Err(invalid("file_id"));
            }
            let result=sqlx::query_scalar("INSERT INTO section_media(shop_id,section_id,media_type,file_id,caption,is_active,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,now(),now()) ON CONFLICT(shop_id,section_id) DO UPDATE SET media_type=$3,file_id=$4,caption=$5,is_active=$6,updated_at=now() RETURNING id")
 .bind(shop).bind(section).bind(kind).bind(file).bind(s("caption","",2000)?).bind(active()?).fetch_one(&mut *ctx.db).await?;
            ("section_media", result)
        }
        AddCard => {
            let customer = reference(ctx, b, "customer_id", "customers")
                .await?
                .ok_or_else(|| invalid("customer_id"))?;
            let card: String = s("card_number", "", 32)?
                .chars()
                .filter(|c| matches!(c,'0'..='9'|'۰'..='۹'|'٠'..='٩'))
                .collect();
            if card.chars().count() < 4 {
                return Err(invalid("card_number"));
            }
            let kind = s("rule_kind", "", 24)?;
            if !matches!(kind, "whitelist" | "block" | "auto_exception") {
                return Err(invalid("rule_kind"));
            }
            let result=sqlx::query_scalar("INSERT INTO card_access_rules(shop_id,customer_id,card_number,rule_kind,note,created_at,updated_at) VALUES($1,$2,$3,$4,$5,now(),now()) RETURNING id")
 .bind(shop).bind(customer).bind(card).bind(kind).bind(s("note","",240)?.trim()).fetch_one(&mut *ctx.db).await?;
            ("card_rule", result)
        }
        SetOverride => {
            let customer = reference(ctx, b, "customer_id", "customers")
                .await?
                .ok_or_else(|| invalid("customer_id"))?;
            let panel = reference(ctx, b, "panel_id", "panels").await?;
            let max = b
                .get("max_trials")
                .map_or(Some(1), Value::as_i64)
                .filter(|n| (0..=100).contains(n))
                .ok_or_else(|| invalid("max_trials"))?;
            // A nullable panel is not protected by the unique constraint. Fence concurrent
            // updates through the parent row under the outer repeatable-read transaction.
            if panel.is_none() {
                sqlx::query("UPDATE customers SET id=id WHERE id=$1 AND shop_id=$2")
                    .bind(customer)
                    .bind(shop)
                    .execute(&mut *ctx.db)
                    .await?;
            }
            let result=sqlx::query_scalar("WITH changed AS (UPDATE test_account_user_overrides SET max_trials=$4,blocked=$5,note=$6,updated_at=now() WHERE shop_id=$1 AND customer_id=$2 AND panel_id IS NOT DISTINCT FROM $3 RETURNING id), inserted AS (INSERT INTO test_account_user_overrides(shop_id,customer_id,panel_id,max_trials,blocked,note,created_at,updated_at) SELECT $1,$2,$3,$4,$5,$6,now(),now() WHERE NOT EXISTS(SELECT FROM changed) RETURNING id) SELECT id FROM changed UNION ALL SELECT id FROM inserted")
 .bind(shop).bind(customer).bind(panel).bind(max).bind(flag(b,"blocked",false)?).bind(s("note","",240)?.trim()).fetch_one(&mut *ctx.db).await?;
            ("test_override", result)
        }
        IgnoreDeposit => {
            let changed=sqlx::query("UPDATE card_sms_deposits SET status='ignored',updated_at=now() WHERE shop_id=$1 AND id=$2 AND status='pending'").bind(shop).bind(id).execute(&mut *ctx.db).await?;
            if changed.rows_affected() == 0 {
                return Err(Failure::NotFound);
            }
            ctx.audit(
                "card_sms_deposit.ignore",
                "card_sms_deposit",
                Some(id),
                None,
                None,
            )
            .await?;
            return Ok(json!({"ok":true}));
        }
        _ => return Err(Failure::Unavailable),
    };
    ctx.audit(&format!("{entity}.save"), entity, Some(new_id), None, None)
        .await?;
    let mut result = json!({"id":new_id});
    if r.op == SetMedia {
        result["section_id"] = json!(section)
    }
    Ok(result)
}

pub(super) async fn resolve(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let status = string(r.body, "status", "resolved", 16)?;
    if !matches!(status, "resolved" | "rejected" | "open") {
        return Err(invalid("status"));
    }
    let reply = string(r.body, "reply", "", 2000)?.trim();
    sqlx::query_scalar("UPDATE service_disputes SET status=$3,staff_reply=$4,resolved_by_staff_id=$5,resolved_at=now(),updated_at=now() WHERE id=$1 AND shop_id=$2 RETURNING jsonb_build_object('id',id,'status',status)")
        .bind(r.id).bind(c.shop).bind(status).bind(reply).bind(c.staff).fetch_optional(&mut *c.db).await?.ok_or(Failure::NotFound)
}

pub(super) async fn prices(c: &mut Context<'_>, b: &Value) -> Result<Value> {
    let mode = string(b, "mode", "percent", 16)?;
    if !matches!(mode, "percent" | "fixed") {
        return Err(invalid("mode"));
    }
    let dry = flag(b, "dry_run", true)?;
    let delta = b["delta"]
        .as_f64()
        .filter(|n| n.is_finite())
        .ok_or_else(|| invalid("delta"))?;
    let selector = |k: &'static str| {
        b.get(k)
            .filter(|v| !v.is_null())
            .map(|v| v.as_i64().ok_or_else(|| invalid(k)))
            .transpose()
    };
    let step = b
        .get("round_step")
        .map_or(Some(1000), Value::as_i64)
        .filter(|n| (1..=1_000_000).contains(n))
        .ok_or_else(|| invalid("round_step"))?;
    // The preview and write share one snapshot and identical half-up rounding.
    let rows:Vec<Value>=sqlx::query_scalar("WITH selected AS MATERIALIZED (
        SELECT id,title,price,CASE WHEN $4 THEN price::numeric*(100+$5::text::numeric)/100 ELSE price::numeric+$5::text::numeric END raw
        FROM plans WHERE shop_id=$1 AND ($2::bigint IS NULL OR panel_id=$2) AND ($3::bigint IS NULL OR category_id=$3)
        ORDER BY id FOR UPDATE
    ), priced AS MATERIALIZED (
        SELECT *,greatest(0,round(raw/$6::bigint)*$6)::bigint AS adjusted FROM selected
    ), changed AS (
        UPDATE plans p SET price=v.adjusted,updated_at=now() FROM priced v WHERE NOT $7 AND p.id=v.id AND p.shop_id=$1 AND p.price<>v.adjusted
    ) SELECT jsonb_build_object('plan_id',id,'title',title,'old_price',price,'new_price',adjusted,'delta',adjusted-price) FROM priced ORDER BY id")
    .bind(c.shop).bind(selector("panel_id")?).bind(selector("category_id")?).bind(mode=="percent").bind(delta.to_string()).bind(step).bind(dry)
    .fetch_all(&mut *c.db).await.map_err(|e|if e.as_database_error().and_then(|e|e.code()).as_deref()==Some("22003"){invalid("delta")}else{e.into()})?;
    Ok(json!({"dry_run":dry,"count":rows.len(),"items":rows}))
}

fn normalize(key: &str, raw: &Value) -> Result<Value> {
    use pauru_core::settings::{boolean, validate_collection, validate_number, validate_text};
    let invalid = || Failure::HttpError(422, "invalid_setting");
    let spec = spec(key).ok_or_else(invalid)?;
    if key == "account_keyboard_layout" {
        return Ok(account_layout(raw));
    }
    if matches!(key, "proxy_telegram_url" | "proxy_panel_url") {
        let text = if raw.is_null() {
            ""
        } else {
            raw.as_str().ok_or_else(invalid)?.trim()
        };
        if !text.is_empty()
            && !reqwest::Url::parse(text).is_ok_and(|url| {
                url.has_host() && matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h")
            })
        {
            return Err(Failure::HttpError(422, "invalid_proxy_url"));
        }
        return Ok(json!(text));
    }
    if raw.is_null() {
        return Ok(Value::Null);
    }
    match spec.kind.as_str() {
        "bool" => Ok(json!(
            raw.as_bool()
                .or_else(|| boolean(raw.as_str().unwrap_or(&raw.to_string())))
                .ok_or_else(invalid)?
        )),
        "int" => {
            if raw.as_str().is_some_and(|s| {
                matches!(s.trim().to_ascii_lowercase().as_str(), "" | "none" | "null")
            }) {
                return Ok(Value::Null);
            }
            let n = raw
                .as_i64()
                .or_else(|| raw.as_str()?.trim().parse().ok())
                .ok_or_else(invalid)?;
            validate_number(key, n.into()).map_err(|_| invalid())?;
            Ok(json!(n))
        }
        "str" => {
            let s = raw.as_str().ok_or_else(invalid)?;
            validate_text(key, s).map_err(|_| invalid())?;
            Ok(json!(s))
        }
        "dict" | "list"
            if (spec.kind == "list" && raw.is_array())
                || (spec.kind == "dict" && raw.is_object()) =>
        {
            validate_collection(key, &raw.to_string()).map_err(|_| invalid())?;
            Ok(raw.clone())
        }
        _ => Err(invalid()),
    }
}

pub(super) async fn patch(ctx: &mut Context<'_>, body: &Value) -> Result<Value> {
    let empty = Map::new();
    let values = body
        .as_object()
        .ok_or_else(|| invalid("values"))?
        .get("values")
        .map(|v| v.as_object().ok_or_else(|| invalid("values")))
        .transpose()?
        .unwrap_or(&empty);
    let mut clean = std::collections::BTreeMap::new();
    for (key, value) in values {
        if !CATALOG.foxima.contains(key) {
            continue;
        }
        let secret = spec(key).ok_or_else(|| invalid("values"))?.secret;
        if secret && value == "••••••••" {
            continue;
        }
        let mut stored = normalize(key, value)?;
        if secret && truthy(&stored) {
            let text = stored.as_str().ok_or_else(|| invalid("values"))?;
            stored = json!({"enc":stock::secret_cipher(b"payment")?.encrypt(text.as_bytes())});
        }
        clean.insert(key, stored);
    }
    for (key, value) in &clean {
        sqlx::query("INSERT INTO shop_settings(shop_id,key,value) VALUES($1,$2,$3) ON CONFLICT(shop_id,key) DO UPDATE SET value=excluded.value")
        .bind(ctx.shop).bind(key).bind(value).execute(&mut *ctx.db).await?;
    }
    Ok(json!({"updated":clean.keys().collect::<Vec<_>>()}))
}
