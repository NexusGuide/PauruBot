use super::*;
use pauru_core::settings::{spec, truthy};

pub(super) async fn domain(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    sqlx::query("SELECT id FROM shops WHERE id=$1 FOR UPDATE")
        .bind(c.shop)
        .fetch_one(&mut *c.db)
        .await?;
    let missing = || Failure::HttpError(404, "domain_not_found");
    match r.op {
        AddDomain => {
            let host = r.body["host"]
                .as_str()
                .and_then(crate::domains::normalize)
                .ok_or(Failure::Rule("domain_invalid"))?;
            let main = std::env::var("PUBLIC_URL")
                .ok()
                .and_then(|v| reqwest::Url::parse(&v).ok())
                .and_then(|url| {
                    url.host_str()
                        .map(|h| h.trim_end_matches('.').to_lowercase())
                });
            if main.as_ref() == Some(&host) {
                return Err(Failure::Rule("domain_is_main"));
            }
            let n: i64 = sqlx::query_scalar("SELECT count(*) FROM shop_domains WHERE shop_id=$1")
                .bind(c.shop)
                .fetch_one(&mut *c.db)
                .await?;
            if n >= 20 {
                return Err(Failure::Rule("domain_limit"));
            }
            let mut row:Value=sqlx::query_scalar("WITH d AS (INSERT INTO shop_domains(shop_id,host,status,for_links,created_at) VALUES($1,$2,'pending',false,now()) ON CONFLICT(host) DO NOTHING RETURNING id,host,for_links,status,error,checked_at,cert_expires_at,cert_issuer,created_at) SELECT row_to_json(d) FROM d")
                .bind(c.shop).bind(host).fetch_optional(&mut *c.db).await?.ok_or(Failure::Conflict("domain_taken"))?;
            c.audit("domain.add", "domain", row["id"].as_i64(), None, None)
                .await?;
            timestamps::row(&mut row);
            return Ok(row);
        }
        RemoveDomain => {
            let id = r.id.ok_or_else(missing)?;
            if sqlx::query("DELETE FROM shop_domains WHERE shop_id=$1 AND id=$2")
                .bind(c.shop)
                .bind(id)
                .execute(&mut *c.db)
                .await?
                .rows_affected()
                != 1
            {
                return Err(missing());
            }
            c.audit("domain.remove", "domain", Some(id), None, None)
                .await?;
        }
        LinkDomain => {
            let id = if r.body["domain_id"].is_null() {
                None
            } else {
                Some(
                    r.body["domain_id"]
                        .as_i64()
                        .ok_or(Failure::Invalid(vec!["domain_id"]))?,
                )
            };
            if let Some(id) = id {
                let ok: bool = sqlx::query_scalar(
                    "SELECT status='ok' FROM shop_domains WHERE shop_id=$1 AND id=$2 FOR UPDATE",
                )
                .bind(c.shop)
                .bind(id)
                .fetch_optional(&mut *c.db)
                .await?
                .ok_or_else(missing)?;
                if !ok {
                    return Err(Failure::Conflict("domain_not_ready"));
                }
            }
            sqlx::query("UPDATE shop_domains SET for_links=coalesce(id=$2,false) WHERE shop_id=$1")
                .bind(c.shop)
                .bind(id)
                .execute(&mut *c.db)
                .await?;
            c.audit("domain.links", "domain", id, None, None).await?;
        }
        _ => return Err(Failure::NotFound),
    }
    Ok(json!({"ok":true}))
}

pub(super) async fn resale(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let profile = if matches!(r.op, MyBot | DisconnectBot) {
        r.report_profile.ok_or(Failure::Forbidden)?
    } else {
        r.id.ok_or(Failure::NotFound)?
    };
    let mut result:Value=sqlx::query_scalar("SELECT jsonb_build_object('connected',false,'balance',coalesce(a.balance,0),
        'discount_percent',greatest(0,least(100,coalesce(r.discount_override,CASE WHEN g.is_active THEN g.discount_percent END,0))),
        'metered',r.billing_mode IN ('usage','hourly'))
        FROM reseller_profiles r LEFT JOIN reseller_groups g ON g.shop_id=r.shop_id AND g.id=r.group_id
        LEFT JOIN ledger_accounts a ON a.shop_id=r.shop_id AND a.customer_id=r.customer_id AND a.kind='wallet'
        WHERE r.shop_id=$1 AND r.id=$2").bind(c.shop).bind(profile).fetch_optional(&mut *c.db).await?.ok_or(Failure::NotFound)?;
    let lock = if r.writes() { " FOR UPDATE" } else { "" };
    let Some(child) = sqlx::query_scalar::<_, i64>(&format!(
        "SELECT id::bigint FROM shops WHERE parent_id=$1 AND reseller_profile_id=$2{lock}"
    ))
    .bind(c.shop)
    .bind(profile)
    .fetch_optional(&mut *c.db)
    .await?
    else {
        return Ok(result);
    };
    if r.writes() {
        if matches!(r.op, StopBot | AllowBot) {
            sqlx::query("INSERT INTO shop_settings(shop_id,key,value) VALUES($1,'resale_blocked',$2) ON CONFLICT(shop_id,key) DO UPDATE SET value=excluded.value")
                .bind(child).bind(json!(r.op==StopBot)).execute(&mut *c.db).await?;
        }
        if r.op != AllowBot {
            if std::env::var("BOT_MODE").as_deref() == Ok("webhook")
                && let Ok(Some(token)) = sessions::login::recovery::bot(r.app, child).await
                && let Ok(client) = reqwest::Client::builder()
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(std::time::Duration::from_secs(5))
                    .build()
            {
                let _ = crate::mini::channel::telegram(
                    &client,
                    &token,
                    "deleteWebhook",
                    json!({"drop_pending_updates":false}),
                )
                .await;
            }
            sqlx::query("UPDATE shops SET status='suspended',bot_token_enc=NULL,bot_user_id=NULL WHERE id=$1 AND parent_id=$2").bind(child).bind(c.shop).execute(&mut *c.db).await?;
        }
        c.audit(
            match r.op {
                AllowBot => "reseller_bot.allowed",
                StopBot => "reseller_bot.stopped_by_staff",
                _ => "reseller_bot.stopped",
            },
            "reseller_profile",
            Some(profile),
            None,
            None,
        )
        .await?;
    }
    let details:Value=sqlx::query_scalar("SELECT jsonb_build_object('connected',bot_token_enc IS NOT NULL,'shop_id',id,'title',title,'bot_username',bot_username,'status',status,
        'customers',(SELECT count(*) FROM customers WHERE shop_id=$1),'active_services',(SELECT count(*) FROM services WHERE shop_id=$1 AND status='active'),
        'orders_month',sold.n,'revenue_month',sold.revenue)
        FROM shops CROSS JOIN (SELECT count(*) n,coalesce(sum(amount),0) revenue FROM orders WHERE shop_id=$1 AND status='completed' AND completed_at>=now()-interval '30 days') sold WHERE id=$1").bind(child).fetch_one(&mut *c.db).await?;
    result
        .as_object_mut()
        .ok_or(Failure::Unavailable)?
        .extend(details.as_object().ok_or(Failure::Unavailable)?.clone());
    let keys = [
        "card_accounts",
        "card_enabled",
        "support_username",
        "resale_markup_percent",
        "resale_prices",
        "bot_enabled",
        "receipt_duplicate_block",
        "trial_enabled",
        "extras_enabled",
        "upgrade_enabled",
        "referral_enabled",
        "resale_blocked",
    ];
    let cfg:Value=sqlx::query_scalar("SELECT coalesce(jsonb_object_agg(key,value),'{}') FROM shop_settings WHERE shop_id=$1 AND key=ANY($2)").bind(child).bind(keys.as_slice()).fetch_one(&mut *c.db).await?;
    result["blocked"] = json!(cfg["resale_blocked"] == true);
    let mut settings = json!({});
    for k in keys {
        if k == "resale_blocked" {
            continue;
        }
        let spec = spec(k).ok_or(Failure::Unavailable)?;
        let value = cfg.get(k).unwrap_or(&spec.default);
        settings[k] = if spec.secret {
            json!({"set":truthy(value)})
        } else {
            value.clone()
        };
    }
    result["settings"] = settings;
    Ok(result)
}

pub(super) async fn progress(c: &Context<'_>, r: Request<'_>) -> Result<Value> {
    use redis::AsyncCommands;
    let missing = || Failure::HttpError(404, "install_not_found");
    let id = r
        .text_key
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .ok_or_else(missing)?;
    let mut redis = r
        .app
        .cache
        .get_multiplexed_async_connection()
        .await
        .map_err(|_| missing())?;
    let raw: Option<String> = redis
        .get(format!("install:{id}"))
        .await
        .map_err(|_| missing())?;
    let value: Value = serde_json::from_str(&raw.ok_or_else(missing)?).map_err(|_| missing())?;
    if value["owner"] != format!("shop:{}", c.shop) {
        return Err(missing());
    }
    Ok(value)
}
pub(super) async fn clear(c: &mut Context<'_>, app: &App) -> Result<Value> {
    let mut removed = 0i64;
    if let Ok(mut redis) = app.cache.get_multiplexed_async_connection().await {
        let mut cursor = 0u64;
        loop {
            let page: redis::RedisResult<(u64, Vec<Vec<u8>>)> = redis::cmd("SCAN")
                .arg(cursor)
                .arg("MATCH")
                .arg("mark:home:*")
                .arg("COUNT")
                .arg(200)
                .query_async(&mut redis)
                .await;
            let Ok((next, keys)) = page else {
                break;
            };
            if !keys.is_empty() {
                let n: redis::RedisResult<i64> =
                    redis::cmd("DEL").arg(keys).query_async(&mut redis).await;
                removed += n.unwrap_or(0);
            }
            cursor = next;
            if cursor == 0 {
                break;
            }
        }
    }
    c.audit(
        "system.clear_cache",
        "shop",
        Some(c.shop),
        None,
        Some(json!({"redis_keys":removed})),
    )
    .await?;
    Ok(json!({"ok":true,"redis_keys":removed}))
}
pub(super) async fn clone_starter(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    use pauru_core::partners::{floor, starter};
    let read = |k: &'static str, default: i64, range: std::ops::RangeInclusive<i64>| {
        r.body
            .get(k)
            .map_or(Some(default), Value::as_i64)
            .filter(|n| range.contains(n))
            .ok_or(Failure::Invalid(vec![k]))
    };
    let markup = read("markup_pct", 20, 0..=500)?;
    let limit = read("limit", 25, 1..=50)?;
    let child = r.id.ok_or(Failure::NotFound)?;
    let cfg:Value=sqlx::query_scalar("SELECT to_jsonb(p) FROM partner_bot_configs p JOIN shops s ON s.id=p.shop_id WHERE p.shop_id=$1 AND p.parent_shop_id=$2 AND s.parent_id=$2 FOR UPDATE OF p,s")
        .bind(child).bind(c.shop).fetch_optional(&mut *c.db).await?.ok_or(Failure::HttpError(404,"partner_bot_not_found"))?;
    let plans:Vec<Value>=sqlx::query_scalar("SELECT to_jsonb(p)||jsonb_build_object('target',b.child_panel_id,'groups',b.allowed_group_ids,'gb_rate',b.min_price_per_gb_override,'day_rate',b.min_price_per_day_override)
        FROM plans p JOIN partner_panel_bindings b ON b.parent_panel_id=p.panel_id AND b.shop_id=$1 AND b.is_active
        JOIN panels child ON child.id=b.child_panel_id AND child.shop_id=$1
        WHERE p.shop_id=$2 AND p.is_active ORDER BY p.sort,p.id LIMIT $3 FOR SHARE OF b,p")
        .bind(child).bind(c.shop).bind(limit).fetch_all(&mut *c.db).await?;
    let mut names = vec![];
    for p in plans {
        let gb = p["data_gb"].as_i64().unwrap_or_default();
        let days = p["days"].as_i64().unwrap_or_default();
        let rate = |k: &str| cfg[k].as_i64().unwrap_or_default();
        let Ok(cost) = floor(
            (
                gb,
                p["gb_rate"]
                    .as_i64()
                    .unwrap_or_else(|| rate("min_price_per_gb")),
                cfg["allow_unlimited_gb"] == true,
                rate("min_unlimited_gb_price"),
            ),
            (
                days,
                p["day_rate"]
                    .as_i64()
                    .unwrap_or_else(|| rate("min_price_per_day")),
                cfg["allow_unlimited_days"] == true,
                rate("min_unlimited_days_price"),
            ),
        ) else {
            continue;
        };
        let price = i64::try_from(starter(
            i64::try_from(cost).map_err(|_| Failure::Rule("invalid_plan_limits"))?,
            p["price"].as_i64().unwrap_or_default(),
            markup,
        ))
        .map_err(|_| Failure::Rule("invalid_plan_limits"))?;
        if price <= 0 {
            continue;
        }
        let mut opts = p["panel_options"].clone();
        if !opts.is_object() {
            opts = json!({});
        }
        if truthy(&p["groups"]) {
            opts["groups"] = p["groups"].clone();
        }
        let name:Option<String>=sqlx::query_scalar("INSERT INTO plans(shop_id,panel_id,title,description,data_gb,days,price,panel_options,sort,is_active,ip_limit,audience,renewable,button_style,created_at,updated_at)
            SELECT $1,$2,left($3,96),left(coalesce($4,''),500),$5,$6,$7,$8,$9,true,0,'all',true,'{}',now(),now()
            WHERE NOT EXISTS(SELECT FROM plans WHERE shop_id=$1 AND title=$3) RETURNING title")
            .bind(child).bind(p["target"].as_i64()).bind(p["title"].as_str()).bind(p["description"].as_str()).bind(gb).bind(days).bind(price).bind(opts).bind(p["sort"].as_i64()).fetch_optional(&mut *c.db).await?;
        names.extend(name);
    }
    c.audit(
        "partner_bot.clone_plans",
        "shop",
        Some(child),
        None,
        Some(json!({"cloned":names.len(),"markup_pct":markup})),
    )
    .await?;
    Ok(json!({"cloned":names.len(),"plan_names":names}))
}
