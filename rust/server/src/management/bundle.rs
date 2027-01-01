//! Explicit projections only. Never serialize complete ORM rows or encrypted settings.
use super::*;
use axum::response::IntoResponse;
use pauru_core::settings::CATALOG;

const PARTS:&[(&str,&str)]=&[
("locations","SELECT title,flag,sort,is_active FROM locations WHERE shop_id=$1 ORDER BY id"),
("categories","SELECT c.title,c.sort,c.is_active,p.title AS parent FROM categories c LEFT JOIN categories p ON p.shop_id=c.shop_id AND p.id=c.parent_id WHERE c.shop_id=$1 ORDER BY c.id"),
("plans","SELECT p.title,p.description,p.price,p.days,p.data_gb,p.ip_limit,p.renewable,p.sort,p.is_active,p.button_style,p.on_hold,p.panel_options,p.username_prefix,p.addons,p.delivery,p.audience,
l.title AS location,c.title AS category,h.name AS panel FROM plans p
LEFT JOIN locations l ON l.id=p.location_id AND l.shop_id=p.shop_id
LEFT JOIN categories c ON c.id=p.category_id AND c.shop_id=p.shop_id
LEFT JOIN panels h ON h.id=p.panel_id AND h.shop_id=p.shop_id WHERE p.shop_id=$1 ORDER BY p.id"),
("discount_codes","SELECT d.code,d.kind,d.value,d.max_discount,d.min_amount,d.max_uses,d.per_customer_limit,d.first_purchase_only,d.sticky,d.is_active,d.note,d.starts_at,d.expires_at,
ARRAY(SELECT p.title FROM jsonb_array_elements_text(d.plan_ids::jsonb) WITH ORDINALITY t(ref,n) JOIN plans p ON p.id::text=t.ref AND p.shop_id=d.shop_id ORDER BY n) AS plans,
ARRAY(SELECT p.title FROM jsonb_array_elements_text(d.account_plan_ids::jsonb) WITH ORDINALITY t(ref,n) JOIN account_plans p ON p.id::text=t.ref AND p.shop_id=d.shop_id ORDER BY n) AS account_plans
FROM discount_codes d WHERE d.shop_id=$1 ORDER BY d.id"),
("reseller_groups","SELECT title,discount_percent,min_topup,max_active_services,is_active FROM reseller_groups WHERE shop_id=$1 ORDER BY id"),
("bot_texts","SELECT locale,key,value FROM bot_texts WHERE shop_id=$1 ORDER BY locale,key"),
("forced_channels","SELECT chat_id,title,url,sort FROM forced_channels WHERE shop_id=$1 ORDER BY id"),
("log_channels","SELECT topic,chat_id,thread_id FROM log_channels WHERE shop_id=$1 ORDER BY id"),
("trust_channels","SELECT chat_id,title,url,kinds,is_active,sort FROM trust_channels WHERE shop_id=$1 ORDER BY id"),
("support_contacts","SELECT title,url,sort FROM support_contacts WHERE shop_id=$1 ORDER BY id"),
];

pub(super) async fn export(c: &mut Context<'_>) -> Result<Value> {
    let (stamp, panels, locations): (String, Value, Value) = sqlx::query_as(
        "SELECT to_char(now() AT TIME ZONE 'UTC','YYYYMMDD-HH24MI'),
 (SELECT coalesce(jsonb_object_agg(id,name),'{}') FROM panels WHERE shop_id=$1),
 (SELECT coalesce(jsonb_object_agg(id,title),'{}') FROM locations WHERE shop_id=$1)",
    )
    .bind(c.shop)
    .fetch_one(&mut *c.db)
    .await?;
    let mut data = json!({"format":"paurubot-bundle","version":1,"app_version":crate::VERSION,"settings":{},"setting_refs":{}});
    let cfg = foxima::loaded(c).await?;
    for spec in &CATALOG.specs {
        let key = spec.key.as_str();
        if spec.secret || spec.group == "backups" {
            continue;
        }
        let Some(value) = cfg.get(key) else { continue };
        let reference = |v: &Value| {
            if key == "custom_location_id" {
                locations.get(v.to_string()).and_then(Value::as_str)
            } else {
                panels.get(v.to_string()).and_then(Value::as_str)
            }
        };
        match key {
            "trial_panel_id" | "custom_panel_id" | "custom_location_id" => {
                if let Some(name) = reference(value) {
                    data["setting_refs"][key] = json!(name)
                }
            }
            "trial_panel_ids" | "service_import_panel_ids" => {
                let names = value
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(reference)
                    .collect::<Vec<_>>();
                if !names.is_empty() {
                    data["setting_refs"][key] = json!(names)
                }
            }
            _ => {
                let chosen = if key == "ticket_body_max" {
                    json!(value.as_i64().unwrap_or(3500).min(3500))
                } else {
                    value.clone()
                };
                if chosen != spec.default {
                    data["settings"][key] = chosen
                }
            }
        }
    }
    for &(key, projection) in PARTS {
        let mut rows: Vec<Value> =
            sqlx::query_scalar(&format!("SELECT to_jsonb(x) FROM ({projection}) x"))
                .bind(c.shop)
                .fetch_all(&mut *c.db)
                .await?;
        if key == "discount_codes" {
            for row in &mut rows {
                timestamps::row(row)
            }
        }
        data[key] = Value::Array(rows);
    }
    c.audit("bundle.export", "shop", None, None, None).await?;
    Ok(json!({"stamp":stamp,"data":data}))
}
pub(super) fn download(body: Value) -> Response {
    let stamp = body["stamp"].as_str().unwrap_or_default();
    (
        [
            (
                "content-disposition",
                format!("attachment; filename=\"paurubot-bundle-{stamp}.json\""),
            ),
            ("content-type", "application/json".into()),
            ("cache-control", "no-store".into()),
            ("x-content-type-options", "nosniff".into()),
        ],
        body["data"].to_string(),
    )
        .into_response()
}
