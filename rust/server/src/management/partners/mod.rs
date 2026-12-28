//! Parent-only partner workflows. All state changes share the authenticated transaction.
use super::*;
use serde_json::Map;
use std::sync::LazyLock;
mod finance;
mod policy;
fn invalid(k: &'static str) -> Failure {
    Failure::Invalid(vec![k])
}
fn text<'a>(b: &'a Value, k: &'static str, max: usize) -> Result<&'a str> {
    let v = b
        .get(k)
        .map_or(Some(""), Value::as_str)
        .ok_or_else(|| invalid(k))?;
    if v.contains('\0') || v.chars().count() > max {
        return Err(invalid(k));
    }
    Ok(v)
}
pub(super) async fn execute(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    match r.op {
        Leaderboard => finance::leaderboard(c).await,
        Defaults | SaveDefaults | Features | SaveFeatures | ResetFeatures => features(c, r).await,
        PartnerTickets | Payouts | Applications => inbox(c, r).await,
        PartnerTicket | PartnerReply | PartnerClose => tickets(c, r).await,
        RejectApp | RejectPay => reject(c, r).await,
        Partners | Partner | ApprovePay | ManualPay => finance::execute(c, r).await,
        _ => policy::execute(c, r).await,
    }
}
static CATALOG: LazyLock<Value> = LazyLock::new(|| {
    let mut v: Value = serde_json::from_str(include_str!(
        "../../../../../paurubot/core/child_features_catalog.json"
    ))
    .expect("feature catalog");
    for f in v["features"].as_array_mut().unwrap() {
        f.as_object_mut().unwrap().retain(|k, _| {
            matches!(
                k.as_str(),
                "key" | "group" | "default" | "title_fa" | "title_en" | "desc_fa" | "desc_en"
            )
        });
    }
    v
});
async fn features(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let mut defaults: Map<String, Value> = CATALOG["features"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["key"].as_str().unwrap().into(), f["default"].clone()))
        .collect();
    let mut overrides = Map::new();
    let id = r.id.unwrap_or(c.shop);
    let mut out = if r.id.is_some() {
        sqlx::query_scalar::<_,Value>("SELECT jsonb_build_object('shop_id',id,'title',title,'bot_username',bot_username,'own_mode',own_mode) FROM shops WHERE id=$1 AND parent_id=$2 AND (reseller_profile_id IS NOT NULL OR own_account_id IS NOT NULL OR own_owner_customer_id IS NOT NULL)").bind(id).bind(c.shop).fetch_optional(&mut *c.db).await?.ok_or(Failure::NotFound)?
    } else {
        json!({})
    };
    let rows=sqlx::query_as::<_,(String,Value)>("SELECT key,value FROM shop_settings WHERE (shop_id=$1 AND key='child_bot_default_features') OR (shop_id=$2 AND key='child_bot_features')").bind(c.shop).bind(id).fetch_all(&mut *c.db).await?;
    for (name, raw) in rows {
        for (k, v) in raw.as_object().into_iter().flatten() {
            if !v.is_boolean() || !defaults.contains_key(k) {
                continue;
            }
            if name == "child_bot_default_features" {
                defaults.insert(k.clone(), v.clone());
            } else {
                overrides.insert(k.clone(), v.clone());
            }
        }
    }
    if r.writes() {
        let base = r.op == SaveDefaults;
        let field = if base { "features" } else { "overrides" };
        if r.op == ResetFeatures {
            overrides.clear();
        } else if let Some(patch) = r.body.get(field) {
            for (k, v) in patch.as_object().ok_or_else(|| invalid(field))? {
                if !defaults.contains_key(k) {
                    return Err(Failure::UnknownFeature(k.clone()));
                }
                if v.is_null() && !base {
                    overrides.remove(k);
                    continue;
                }
                if !v.is_boolean() {
                    return Err(invalid(field));
                }
                if base {
                    defaults.insert(k.clone(), v.clone());
                } else {
                    overrides.insert(k.clone(), v.clone());
                }
            }
        }
        let (key, action, values) = if base {
            (
                "child_bot_default_features",
                "child_bots.feature_defaults_updated",
                &defaults,
            )
        } else {
            (
                "child_bot_features",
                if r.op == ResetFeatures {
                    "child_bot.features_reset"
                } else {
                    "child_bot.features_updated"
                },
                &overrides,
            )
        };
        sqlx::query("INSERT INTO shop_settings(shop_id,key,value) VALUES($1,$2,$3) ON CONFLICT(shop_id,key) DO UPDATE SET value=excluded.value").bind(id).bind(key).bind(json!(values)).execute(&mut *c.db).await?;
        let audit = if r.op == ResetFeatures {
            json!({})
        } else {
            json!({(field):values})
        };
        c.audit(action, "shop", Some(id), None, Some(audit)).await?;
    }
    let locked = out["own_mode"] == "partner_panels";
    if r.writes() {
        out = json!({})
    } else {
        out["groups"] = CATALOG["groups"].clone();
        out["catalog"] = CATALOG["features"].clone();
    }
    if !r.writes() || r.id.is_none() {
        out["defaults"] = json!(defaults)
    }
    if r.id.is_some() {
        defaults.extend(overrides.clone());
        out["shop_id"] = json!(id);
        out["overrides"] = json!(overrides);
        out["hard_locks"] = if locked {
            defaults.insert("card_payments".into(), json!(false));
            json!({"card_payments":"partner_card_always_locked"})
        } else {
            json!({})
        };
        out["effective"] = json!(defaults);
    }
    Ok(out)
}

async fn inbox(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let (table, cols, order) = match r.op {
        Applications => (
            "partner_applications",
            "r.customer_id,c.username customer_username,r.contact_info,r.channel_or_brand,r.expected_monthly_sales,r.note,r.preset_id,r.created_shop_id,r.admin_note,r.reviewed_at,r.completed_at",
            "r.id",
        ),
        Payouts => (
            "partner_payout_requests",
            "r.amount,r.method,r.destination,r.holder_name,r.reference,r.admin_note,r.reviewed_at",
            "r.id",
        ),
        _ => (
            "partner_tickets",
            "r.subject,r.priority,r.related_order_id,r.related_service_id,r.updated_at",
            "r.updated_at",
        ),
    };
    let (shop, join) = if r.op == Applications {
        ("", "")
    } else {
        (
            "r.shop_id,s.title shop_title,s.bot_username,",
            "JOIN shops s ON s.id=r.shop_id AND s.parent_id=r.parent_shop_id",
        )
    };
    let sql=format!("SELECT to_jsonb(t) FROM (SELECT r.id,r.status,r.created_at,{shop}{cols},
 CASE WHEN coalesce(c.username,'')<>'' THEN '@'||c.username ELSE
 coalesce(nullif(trim(c.first_name),'')||' · ','')||CASE WHEN c.telegram_id>0 THEN c.telegram_id::text ELSE '#'||c.id::text END END customer_name
 FROM {table} r JOIN customers c ON c.id=r.customer_id AND c.shop_id=r.parent_shop_id {join}
 WHERE r.parent_shop_id=$1 AND ($2::text IS NULL OR r.status=$2) ORDER BY {order} DESC LIMIT 100)t");
    let mut rows = sqlx::query_scalar::<_, Value>(&sql)
        .bind(c.shop)
        .bind(r.status.filter(|s| !s.is_empty()))
        .fetch_all(&mut *c.db)
        .await?;
    for row in &mut rows {
        timestamps::row(row)
    }
    Ok(json!({"items":rows}))
}
async fn tickets(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let id = r.id.ok_or(Failure::NotFound)?;
    let lock = if r.writes() { " FOR UPDATE" } else { "" };
    let sql = format!(
        "SELECT to_jsonb(t) FROM (SELECT id,shop_id,subject,priority,status,related_order_id,related_service_id,created_at FROM partner_tickets WHERE parent_shop_id=$1 AND id=$2{lock}) t"
    );
    let mut ticket = sqlx::query_scalar::<_, Value>(&sql)
        .bind(c.shop)
        .bind(id)
        .fetch_optional(&mut *c.db)
        .await?
        .ok_or(Failure::PartnerMissing("ticket_not_found"))?;
    if r.op == PartnerTicket {
        timestamps::row(&mut ticket);
        let mut messages=sqlx::query_scalar::<_,Value>("SELECT to_jsonb(t) FROM (SELECT id,author_type,body,created_at FROM partner_ticket_messages WHERE ticket_id=$1 ORDER BY id)t").bind(id).fetch_all(&mut *c.db).await?;
        for v in &mut messages {
            timestamps::row(v)
        }
        return Ok(json!({"ticket":ticket,"messages":messages}));
    }
    if r.op == PartnerClose {
        if ticket["status"] != "closed" {
            sqlx::query("UPDATE partner_tickets SET status='closed',closed_at=now(),updated_at=now() WHERE id=$1 AND parent_shop_id=$2").bind(id).bind(c.shop).execute(&mut *c.db).await?;
            c.audit(
                "partner_ticket.close",
                "partner_ticket",
                Some(id),
                None,
                None,
            )
            .await?;
        }
        return Ok(json!({"id":id,"status":"closed"}));
    }
    if ticket["status"] == "closed" {
        return Err(Failure::Rule("ticket_closed"));
    }
    let body = text(r.body, "body", 4000)?.trim();
    if body.is_empty() {
        return Err(Failure::Rule("ticket_content_required"));
    }
    let mut v=sqlx::query_scalar::<_,Value>("INSERT INTO partner_ticket_messages(ticket_id,author_type,author_id,body,created_at) VALUES($1,'staff',$2,$3,now()) RETURNING jsonb_build_object('id',id,'created_at',created_at,'status','answered')").bind(id).bind(c.staff).bind(body).fetch_one(&mut *c.db).await?;
    sqlx::query("UPDATE partner_tickets SET status='answered',updated_at=now() WHERE id=$1 AND parent_shop_id=$2").bind(id).bind(c.shop).execute(&mut *c.db).await?;
    timestamps::row(&mut v);
    c.audit(
        "partner_ticket.reply",
        "partner_ticket",
        Some(id),
        None,
        Some(json!({"message_id":v["id"]})),
    )
    .await?;
    Ok(v)
}
async fn reject(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let app = r.op == RejectApp;
    let (table, entity, extra, missing, rule) = if app {
        (
            "partner_applications",
            "partner_application",
            ",updated_at=now()",
            "application_not_found",
            "application_not_reviewable",
        )
    } else {
        (
            "partner_payout_requests",
            "partner_payout_request",
            "",
            "payout_request_not_found",
            "payout_request_not_pending",
        )
    };
    let note = text(r.body, "admin_note", 1000)?;
    let id = r.id.ok_or(Failure::NotFound)?;
    let status = sqlx::query_scalar::<_, String>(&format!(
        "SELECT status FROM {table} WHERE id=$1 AND parent_shop_id=$2 FOR UPDATE"
    ))
    .bind(id)
    .bind(c.shop)
    .fetch_optional(&mut *c.db)
    .await?
    .ok_or(Failure::PartnerMissing(missing))?;
    if !(status == "pending" || app && status == "approved") {
        return Err(Failure::Rule(rule));
    }
    sqlx::query(&format!("UPDATE {table} SET status='rejected',reviewed_at=now(),reviewed_by_staff_id=$3,admin_note=$4{extra} WHERE id=$1 AND parent_shop_id=$2")).bind(id).bind(c.shop).bind(c.staff).bind(note.trim()).execute(&mut *c.db).await?;
    c.audit(
        &format!("{entity}.reject"),
        entity,
        Some(id),
        None,
        Some(json!({"admin_note":note})),
    )
    .await?;
    Ok(json!({"id":id,"status":"rejected"}))
}
