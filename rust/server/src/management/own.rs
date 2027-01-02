use super::*;

async fn describe(c: &mut Context<'_>, child: i64, owner: i64) -> Result<Value> {
    Ok(sqlx::query_scalar("WITH cfg AS (
 SELECT coalesce(jsonb_object_agg(key,value),'{}'::jsonb) d FROM shop_settings
 WHERE shop_id=$1 AND key IN ('own_sales_paused','own_sales_hold','own_bot_expires_at','trial_enabled'))
 SELECT jsonb_build_object('shop_id',s.id,'title',s.title,'bot_username',s.bot_username,
 'connected',s.status='active' AND s.bot_token_enc IS NOT NULL,'account_id',s.own_account_id,
 'paused',coalesce(d->>'own_sales_paused',''),'hold',coalesce(d->'own_sales_hold','false'::jsonb),
 'trial_enabled',coalesce(d->'trial_enabled','true'::jsonb),'expires_at',nullif(d->>'own_bot_expires_at',''),
 'customers',(SELECT count(*) FROM customers WHERE shop_id=s.id),
 'active_services',(SELECT count(*) FROM services WHERE shop_id=s.id AND status='active'),
 'admins',coalesce((SELECT jsonb_agg(jsonb_build_object('telegram_id',telegram_id,'owner',telegram_id IS NOT DISTINCT FROM $2,'name',coalesce(display_name,'')) ORDER BY telegram_id IS DISTINCT FROM $2,id)
 FROM staff WHERE shop_id=s.id AND role='merchant' AND is_active),'[]'::jsonb),'max_admins',3)
 FROM shops s CROSS JOIN cfg WHERE s.id=$1 AND s.parent_id=$3").bind(child).bind(owner).bind(c.shop).fetch_one(&mut *c.db).await?)
}

async fn add(c: &mut Context<'_>, child: i64, owner: i64, tg: i64) -> Result<()> {
    let existing: Option<bool> = sqlx::query_scalar(
        "SELECT is_active FROM staff WHERE shop_id=$1 AND telegram_id=$2 FOR UPDATE",
    )
    .bind(child)
    .bind(tg)
    .fetch_optional(&mut *c.db)
    .await?;
    if existing == Some(true) {
        return Err(Failure::Conflict("own_admin_exists"));
    }
    let extra:i64=sqlx::query_scalar("SELECT count(*) FROM staff WHERE shop_id=$1 AND role='merchant' AND is_active AND telegram_id IS DISTINCT FROM $2").bind(child).bind(owner).fetch_one(&mut *c.db).await?;
    if extra >= 3 {
        return Err(Failure::HttpError(422, "own_admin_limit"));
    }
    if existing.is_some() {
        sqlx::query("UPDATE staff SET role='merchant',is_active=true,session_version=session_version+1 WHERE shop_id=$1 AND telegram_id=$2").bind(child).bind(tg).execute(&mut *c.db).await?;
    } else {
        sqlx::query("INSERT INTO staff(shop_id,role,telegram_id,display_name,is_active,session_version,created_at)
 VALUES($1,'merchant',$2,coalesce((SELECT left(coalesce('@'||nullif(username,''),nullif(first_name,''),telegram_id::text),96) FROM customers WHERE shop_id IN ($1,$3) AND telegram_id=$2 ORDER BY shop_id=$1 DESC LIMIT 1),''),true,1,now())").bind(child).bind(tg).bind(c.shop).execute(&mut *c.db).await?;
    }
    Ok(())
}

pub(super) async fn execute(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let customer = r.id.ok_or(Failure::NotFound)?;
    let owner: i64 =
        sqlx::query_scalar("SELECT telegram_id::bigint FROM customers WHERE id=$1 AND shop_id=$2")
            .bind(customer)
            .bind(c.shop)
            .fetch_optional(&mut *c.db)
            .await?
            .ok_or(Failure::NotFound)?;
    // A real update serializes competing adds even under REPEATABLE READ.
    let child:Option<i64>=sqlx::query_scalar("SELECT s.id::bigint FROM shops s JOIN panel_accounts a ON a.id=s.own_account_id AND s.parent_id=a.shop_id WHERE s.parent_id=$1 AND a.customer_id=$2 ORDER BY s.id LIMIT 1").bind(c.shop).bind(customer).fetch_optional(&mut *c.db).await?;
    if r.op == OwnDetails {
        let mut accounts:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',a.id,'username',a.username,'status',a.status,'plan_title',p.title,'data_limit',a.data_limit,'used_bytes',a.used_bytes,'max_users',a.max_users,'users_count',a.users_count,'expire_at',a.expire_at,'usable',a.status='active')
 FROM panel_accounts a JOIN panels h ON h.id=a.panel_id AND h.shop_id=a.shop_id LEFT JOIN account_plans p ON p.id=a.plan_id AND p.shop_id=a.shop_id
 WHERE a.shop_id=$1 AND a.customer_id=$2 AND a.status<>'deleted' AND h.kind='pasarguard' ORDER BY a.id DESC").bind(c.shop).bind(customer).fetch_all(&mut *c.db).await?;
        for account in &mut accounts {
            timestamps::row(account)
        }
        let bot = match child {
            None => Value::Null,
            Some(id) => describe(c, id, owner).await?,
        };
        return Ok(json!({"accounts":accounts,"bot":bot}));
    }
    let child = child.ok_or(Failure::NotFound)?;
    sqlx::query("UPDATE shops SET updated_at=now() WHERE id=$1 AND parent_id=$2 RETURNING id")
        .bind(child)
        .bind(c.shop)
        .fetch_one(&mut *c.db)
        .await?;
    let mut after = json!({"shop_id":child});
    let action = match r.op {
        OwnExpiry => {
            if !r.body.is_object() {
                return Err(Failure::Invalid(vec!["days"]));
            }
            after["expires_at"] = json!(expiry(c, child, &r.body["days"]).await?);
            "own_bot.expiry"
        }
        OwnHold => {
            let hold = r.body["hold"]
                .as_bool()
                .ok_or(Failure::Invalid(vec!["hold"]))?;
            sqlx::query("INSERT INTO shop_settings(shop_id,key,value) VALUES($1,'own_sales_hold',$2) ON CONFLICT(shop_id,key) DO UPDATE SET value=excluded.value").bind(child).bind(json!(hold)).execute(&mut *c.db).await?;
            let paused:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM shop_settings WHERE shop_id=$1 AND key='own_sales_paused' AND coalesce(value#>>'{}','')<>'')").bind(child).fetch_one(&mut *c.db).await?;
            if hold || !paused {
                use pauru_server::queue;
                let alert = if hold {
                    "own_paused_hold"
                } else {
                    "own_resumed"
                };
                queue::enqueue(
                    c.db,
                    queue::Job {
                        shop: Some(child),
                        queue: "notify",
                        kind: "own_panel_alert",
                        payload: &json!({"shop_id":child,"alert":alert}),
                        dedupe: None,
                        maximum: 8,
                        delay_seconds: 0.,
                    },
                    c.cid,
                )
                .await?;
            }
            if hold {
                "own_bot.hold"
            } else {
                "own_bot.release"
            }
        }
        OwnDisconnect => {
            if std::env::var("BOT_MODE").as_deref() == Ok("webhook")
                && let Ok(Some(token)) = sessions::login::recovery::bot(r.app, child).await
                && let Ok(client) = reqwest::Client::builder()
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(std::time::Duration::from_secs(4))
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
            "own_bot.disconnect"
        }
        OwnAdd => {
            let tg = r.body["telegram_id"]
                .as_i64()
                .filter(|v| (1..=10_000_000_000_000).contains(v))
                .ok_or(Failure::Invalid(vec!["telegram_id"]))?;
            add(c, child, owner, tg).await?;
            after["telegram_id"] = json!(tg);
            "own_bot.admin_add"
        }
        OwnRemove => {
            let tg = r.binding.ok_or(Failure::Invalid(vec!["telegram_id"]))?;
            if tg == owner {
                return Err(Failure::HttpError(422, "own_admin_is_owner"));
            }
            if sqlx::query("UPDATE staff SET is_active=false,session_version=session_version+1 WHERE shop_id=$1 AND telegram_id=$2 AND role='merchant' AND is_active").bind(child).bind(tg).execute(&mut *c.db).await?.rows_affected()==0{return Err(Failure::HttpError(404,"own_admin_not_found"))}
            after["telegram_id"] = json!(tg);
            "own_bot.admin_remove"
        }
        _ => return Err(Failure::NotFound),
    };
    c.audit(action, "customer", Some(customer), None, Some(after))
        .await?;
    Ok(json!({"bot":describe(c,child,owner).await?}))
}
async fn expiry(c: &mut Context<'_>, child: i64, days: &Value) -> Result<Option<String>> {
    let days = if days.is_null() {
        None
    } else {
        Some(
            days.as_i64()
                .filter(|d| (1..=3650).contains(d))
                .ok_or(Failure::Invalid(vec!["days"]))?,
        )
    };
    let (old,paused):(String,String)=sqlx::query_as("SELECT coalesce(max(value#>>'{}') FILTER(WHERE key='own_bot_expires_at'),''),coalesce(max(value#>>'{}') FILTER(WHERE key='own_sales_paused'),'') FROM shop_settings WHERE shop_id=$1 AND key IN ('own_bot_expires_at','own_sales_paused')").bind(child).fetch_one(&mut *c.db).await?;
    let end: Option<String> = if let Some(days) = days {
        Some(sqlx::query_scalar("SELECT to_char((greatest(clock_timestamp(),nullif($1,'')::timestamptz) AT TIME ZONE 'UTC') + $2::bigint * interval '1 day','YYYY-MM-DD\"T\"HH24:MI:SS')||'+00:00'").bind(old).bind(days).fetch_one(&mut *c.db).await?)
    } else {
        None
    };
    sqlx::query("INSERT INTO shop_settings(shop_id,key,value) VALUES($1,'own_bot_expires_at',$2),($1,'own_bot_expiry_warned','\"\"') ON CONFLICT(shop_id,key) DO UPDATE SET value=excluded.value").bind(child).bind(json!(end.as_deref().unwrap_or(""))).execute(&mut *c.db).await?;
    let (status,expired,data,used,users,count):(String,bool,i64,i64,i64,i64)=sqlx::query_as("SELECT a.status::text,coalesce(a.expire_at<=now(),false),coalesce(a.data_limit,0)::bigint,a.used_bytes::bigint,coalesce(a.max_users,0)::bigint,a.users_count::bigint FROM shops s JOIN panel_accounts a ON a.id=s.own_account_id AND a.shop_id=s.parent_id WHERE s.id=$1 FOR SHARE OF a").bind(child).fetch_one(&mut *c.db).await?;
    let reason = pauru_core::fulfillment::blocking(&status, expired, data, used, users, count);
    if reason != paused
        && (!reason.is_empty() || panel_access::first_groups(c.db, child).await?.is_some())
    {
        sqlx::query("INSERT INTO shop_settings(shop_id,key,value) VALUES($1,'own_sales_paused',$2) ON CONFLICT(shop_id,key) DO UPDATE SET value=excluded.value").bind(child).bind(json!(reason)).execute(&mut *c.db).await?;
        let alert = if reason.is_empty() {
            "own_resumed".to_owned()
        } else {
            format!("own_paused_{reason}")
        };
        use pauru_server::queue;
        queue::enqueue(
            c.db,
            queue::Job {
                shop: Some(child),
                queue: "notify",
                kind: "own_panel_alert",
                payload: &json!({"shop_id":child,"alert":alert}),
                dedupe: None,
                maximum: 8,
                delay_seconds: 0.,
            },
            c.cid,
        )
        .await?;
    }
    Ok(end)
}
