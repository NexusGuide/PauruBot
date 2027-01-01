use super::*;
use pauru_core::access;

async fn row(c: &mut Context<'_>, id: i64) -> Result<Value> {
    let mut profile:Value=sqlx::query_scalar("SELECT to_jsonb(p)-'shop_id' FROM reseller_profiles p WHERE id=$1 AND shop_id=$2 FOR UPDATE")
    .bind(id).bind(c.shop).fetch_optional(&mut *c.db).await?.ok_or(Failure::NotFound)?;
    timestamps::row(&mut profile);
    Ok(profile)
}
async fn group(c: &mut Context<'_>, id: Option<i64>) -> Result<()> {
    if let Some(id) = id {
        sqlx::query("SELECT id FROM reseller_groups WHERE id=$1 AND shop_id=$2 FOR SHARE")
            .bind(id)
            .bind(c.shop)
            .fetch_optional(&mut *c.db)
            .await?
            .ok_or(Failure::NotFound)?;
    }
    Ok(())
}
async fn parent(c: &mut Context<'_>, id: i64, own: bool) -> Result<i64> {
    sqlx::query_scalar("SELECT greatest(0,least(100,coalesce(p.discount_override,CASE WHEN g.is_active THEN g.discount_percent END,0)))::bigint
    FROM reseller_profiles p LEFT JOIN reseller_groups g ON g.shop_id=p.shop_id AND g.id=p.group_id WHERE p.id=$1 AND p.shop_id=$2
    AND (NOT $3 OR (p.parent_id IS NULL AND p.is_active AND (p.expires_at IS NULL OR p.expires_at>now()))) FOR UPDATE OF p")
    .bind(id).bind(c.shop).bind(own).fetch_optional(&mut *c.db).await?.ok_or(Failure::NotFound)
}
async fn sub(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let pid = r.report_profile.ok_or(Failure::NotFound)?;
    let discount = r.body["discount_percent"]
        .as_i64()
        .filter(|v| (0..=100).contains(v))
        .ok_or(Failure::Invalid(vec!["discount_percent"]))?;
    let max = parent(c, pid, true).await?;
    let (id, prior, action) = if r.op == AddSub {
        let telegram = r.body["telegram_id"]
            .as_i64()
            .filter(|v| *v > 0)
            .ok_or(Failure::Invalid(vec!["telegram_id"]))?;
        let customer: i64 = sqlx::query_scalar(
            "SELECT id FROM customers WHERE shop_id=$1 AND telegram_id=$2 FOR UPDATE",
        )
        .bind(c.shop)
        .bind(telegram)
        .fetch_optional(&mut *c.db)
        .await?
        .ok_or(Failure::HttpError(404, "customer_must_start_bot"))?;
        let p = row(c, pid).await?;
        if p["customer_id"] == customer {
            return Err(Failure::Rule("customer_not_found"));
        }
        if sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM reseller_profiles WHERE customer_id=$1)",
        )
        .bind(customer)
        .fetch_one(&mut *c.db)
        .await?
        {
            return Err(Failure::Rule("already_reseller"));
        }
        let n: i64 =
            sqlx::query_scalar("SELECT count(*) FROM reseller_profiles WHERE parent_id=$1")
                .bind(pid)
                .fetch_one(&mut *c.db)
                .await?;
        if p["max_subresellers"].as_i64().is_some_and(|v| n >= v) {
            return Err(Failure::Rule("subreseller_limit"));
        }
        if discount > max {
            return Err(Failure::Rule("subreseller_discount_too_high"));
        }
        let id=sqlx::query_scalar("INSERT INTO reseller_profiles(shop_id,customer_id,parent_id,group_id,discount_override,permissions,expires_at,is_active,created_at)
        SELECT shop_id,$2,id,group_id,$3,coalesce((SELECT json_agg(v) FROM jsonb_array_elements_text(permissions::jsonb) v WHERE v<>'resellers.sub' AND v NOT LIKE 'resale.%'),'[]'),expires_at,true,now() FROM reseller_profiles WHERE id=$1 AND shop_id=$4 RETURNING id")
        .bind(pid).bind(customer).bind(discount).bind(c.shop).fetch_one(&mut *c.db).await?;
        (id, None, "subreseller.create")
    } else {
        let id = r.id.ok_or(Failure::NotFound)?;
        let prior = row(c, id).await?;
        if prior["parent_id"] != pid {
            return Err(Failure::NotFound);
        }
        if discount > max {
            return Err(Failure::Rule("subreseller_discount_too_high"));
        }
        let active = r
            .body
            .get("is_active")
            .map_or(Some(true), Value::as_bool)
            .ok_or(Failure::Invalid(vec!["is_active"]))?;
        sqlx::query("UPDATE reseller_profiles SET discount_override=$2,is_active=$3 WHERE id=$1 AND parent_id=$4").bind(id).bind(discount).bind(active).bind(pid).execute(&mut *c.db).await?;
        (id, Some(prior), "subreseller.update")
    };
    let mut after = row(c, id).await?;
    c.audit(
        action,
        "reseller_profile",
        Some(id),
        prior,
        Some(after.clone()),
    )
    .await?;
    after
        .as_object_mut()
        .ok_or(Failure::Unavailable)?
        .retain(|k, _| {
            matches!(
                k.as_str(),
                "id" | "customer_id"
                    | "discount_override"
                    | "is_active"
                    | "expires_at"
                    | "created_at"
            )
        });
    Ok(after)
}

fn integer(b: &Value, k: &'static str, lo: i64, hi: i64) -> Result<Option<i64>> {
    b.get(k)
        .filter(|v| !v.is_null())
        .map(|v| {
            v.as_i64()
                .filter(|n| (lo..=hi).contains(n))
                .ok_or(Failure::Invalid(vec![k]))
        })
        .transpose()
}
async fn save(c: &mut Context<'_>, b: &Value) -> Result<Value> {
    let customer = b["customer_id"]
        .as_i64()
        .ok_or(Failure::Invalid(vec!["customer_id"]))?;
    let gid = integer(b, "group_id", 1, i64::MAX)?;
    let pid = integer(b, "parent_id", 1, i64::MAX)?;
    let discount = integer(b, "discount_override", 0, 100)?;
    let active = b
        .get("is_active")
        .map_or(Some(true), Value::as_bool)
        .ok_or(Failure::Invalid(vec!["is_active"]))?;
    let perms: Vec<String> =
        serde_json::from_value(b.get("permissions").cloned().unwrap_or(json!([])))
            .map_err(|_| Failure::Invalid(vec!["permissions"]))?;
    if perms.iter().any(|k| !access::allows("reseller", k, None)) {
        return Err(Failure::Rule("permission_not_allowed_for_resellers"));
    }
    let mode = b
        .get("billing_mode")
        .map_or(Some("prepaid"), Value::as_str)
        .filter(|s| matches!(*s, "prepaid" | "usage" | "hourly"))
        .ok_or(Failure::Invalid(vec!["billing_mode"]))?;
    let gb = integer(b, "gb_price", 0, 1_000_000_000)?.unwrap_or_default();
    let hourly = integer(b, "hourly_price", 0, 1_000_000_000)?.unwrap_or_default();
    if mode == "usage" && gb == 0 {
        return Err(Failure::Rule("gb_price_required"));
    }
    if mode == "hourly" && hourly == 0 {
        return Err(Failure::Rule("hourly_price_required"));
    }
    if !b["expires_at"].is_null() && !b["expires_at"].is_string() {
        return Err(Failure::Invalid(vec!["expires_at"]));
    }
    let expires = announcements::date(c, "expires_at", b["expires_at"].as_str()).await?;
    sqlx::query("SELECT id FROM customers WHERE id=$1 AND shop_id=$2 FOR UPDATE")
        .bind(customer)
        .bind(c.shop)
        .fetch_optional(&mut *c.db)
        .await?
        .ok_or(Failure::NotFound)?;
    group(c, gid).await?;
    let existing: Option<i64> =
        sqlx::query_scalar("SELECT id FROM reseller_profiles WHERE shop_id=$1 AND customer_id=$2")
            .bind(c.shop)
            .bind(customer)
            .fetch_optional(&mut *c.db)
            .await?;
    let prior = if let Some(id) = existing {
        Some(row(c, id).await?)
    } else {
        None
    };
    if let Some(pid) = pid {
        let max = parent(c, pid, false).await?;
        if existing == Some(pid) || !row(c, pid).await?["parent_id"].is_null() {
            return Err(Failure::Rule("parent_must_be_level_one"));
        }
        if sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM reseller_profiles WHERE parent_id=$1)",
        )
        .bind(existing)
        .fetch_one(&mut *c.db)
        .await?
        {
            return Err(Failure::Rule("reseller_has_subresellers"));
        }
        if discount.is_some_and(|v| v > max) {
            return Err(Failure::Rule("subreseller_discount_too_high"));
        }
    }
    let switch = mode != "prepaid"
        && prior
            .as_ref()
            .is_none_or(|p| p["billing_mode"] == "prepaid");
    let id=sqlx::query_scalar("INSERT INTO reseller_profiles AS p(shop_id,customer_id,group_id,parent_id,discount_override,is_active,permissions,expires_at,billing_mode,gb_price,hourly_price,credit_limit,max_purchases_per_day,max_subresellers,max_active_services,max_total_gb,low_balance_threshold,last_billed_at,created_at)
    VALUES($1,$2,$3,$4,$5,$6,$7,$8::text::timestamptz,$9,$10,$11,$12,$13,$14,$15,$16,$17,CASE WHEN $18 THEN now() END,now())
    ON CONFLICT(customer_id) DO UPDATE SET group_id=$3,parent_id=$4,discount_override=$5,is_active=$6,permissions=$7,expires_at=excluded.expires_at,billing_mode=$9,gb_price=$10,hourly_price=$11,credit_limit=$12,max_purchases_per_day=$13,max_subresellers=$14,max_active_services=$15,max_total_gb=$16,low_balance_threshold=$17,last_billed_at=CASE WHEN $18 THEN now() ELSE p.last_billed_at END WHERE p.shop_id=$1 RETURNING id")
    .bind(c.shop).bind(customer).bind(gid).bind(pid).bind(discount).bind(active).bind(json!(perms)).bind(expires.as_str()).bind(mode).bind(gb).bind(hourly)
    .bind(integer(b,"credit_limit",0,100_000_000_000)?.unwrap_or_default()).bind(integer(b,"max_purchases_per_day",1,i32::MAX.into())?).bind(integer(b,"max_subresellers",0,10000)?).bind(integer(b,"max_active_services",1,i32::MAX.into())?).bind(integer(b,"max_total_gb",1,i32::MAX.into())?).bind(integer(b,"low_balance_threshold",0,100_000_000_000)?).bind(switch)
    .fetch_one(&mut *c.db).await?;
    if switch {
        sqlx::query("UPDATE services SET billed_bytes=coalesce(used_bytes,0) WHERE shop_id=$1 AND customer_id=$2").bind(c.shop).bind(customer).execute(&mut *c.db).await?;
    }
    let after = row(c, id).await?;
    c.audit(
        "reseller.upsert",
        "reseller_profile",
        Some(id),
        prior,
        Some(after.clone()),
    )
    .await?;
    Ok(after)
}

async fn login(c: &mut Context<'_>, id: i64) -> Result<Option<String>> {
    if let Some((name,active))=sqlx::query_as::<_,(Option<String>,bool)>("SELECT username,is_active FROM staff WHERE reseller_profile_id=$1 AND shop_id=$2 ORDER BY id LIMIT 1").bind(id).bind(c.shop).fetch_optional(&mut *c.db).await?{
        return Ok(if active{name}else{None})
    }
    let Some((telegram,display))=sqlx::query_as::<_,(i64,String)>("SELECT c.telegram_id,left(coalesce('@'||nullif(c.username,''),nullif(c.first_name,''),c.telegram_id::text),96)
    FROM reseller_profiles p JOIN customers c ON c.shop_id=p.shop_id AND c.id=p.customer_id
    WHERE p.shop_id=$1 AND p.id=$2 AND c.telegram_id>0 AND coalesce((SELECT value::text::boolean FROM shop_settings WHERE shop_id=$1 AND key='reseller_web_access'),true)")
    .bind(c.shop).bind(id).fetch_optional(&mut *c.db).await? else{return Ok(None)};
    let base = format!("r{telegram}");
    let mut name = base.clone();
    for _ in 0..8 {
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext(lower($1))::bigint)")
            .bind(&name)
            .execute(&mut *c.db)
            .await?;
        let inserted=sqlx::query("INSERT INTO staff(shop_id,role,username,telegram_id,display_name,reseller_profile_id,is_active,session_version,created_at)
        SELECT $1,'reseller',$2,$3,$4,$5,true,1,now() WHERE NOT EXISTS(SELECT FROM staff WHERE lower(username)=lower($2)) ON CONFLICT DO NOTHING")
        .bind(c.shop).bind(&name).bind(telegram).bind(&display).bind(id).execute(&mut *c.db).await?;
        if inserted.rows_affected() == 1 {
            return Ok(Some(name));
        }
        let mut bytes = [0; 2];
        getrandom::getrandom(&mut bytes).map_err(|_| Failure::Unavailable)?;
        name = format!("{base}_{:04x}", u16::from_be_bytes(bytes));
    }
    Err(Failure::Conflict("username_taken"))
}

async fn decision(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let id = r.id.ok_or(Failure::NotFound)?;
    let approve = r.body["approve"]
        .as_bool()
        .ok_or(Failure::Invalid(vec!["approve"]))?;
    let (customer,status):(i64,String)=sqlx::query_as("SELECT a.customer_id,a.status FROM reseller_applications a JOIN customers u ON u.id=a.customer_id AND u.shop_id=a.shop_id WHERE a.id=$1 AND a.shop_id=$2 FOR UPDATE OF a,u").bind(id).bind(c.shop).fetch_optional(&mut *c.db).await?.ok_or(Failure::NotFound)?;
    if status != "pending" {
        return Err(Failure::Conflict("already_decided"));
    }
    let username = if approve {
        let gid = r.body["group_id"]
            .as_i64()
            .ok_or(Failure::Rule("group_required"))?;
        group(c, Some(gid)).await?;
        let mut perms = access::grants("reseller", None);
        perms.retain(|p| !matches!(*p, "resellers.sub" | "resellers.bot"));
        perms.sort_unstable();
        let profile:i64=sqlx::query_scalar("INSERT INTO reseller_profiles AS p(shop_id,customer_id,group_id,permissions,is_active,created_at) VALUES($1,$2,$3,$4,true,now()) ON CONFLICT(customer_id) DO UPDATE SET group_id=$3,is_active=true WHERE p.shop_id=$1 RETURNING id")
        .bind(c.shop).bind(customer).bind(gid).bind(json!(perms)).fetch_one(&mut *c.db).await?;
        login(c, profile).await?
    } else {
        None
    };
    sqlx::query("UPDATE reseller_applications SET status=$2,reviewed_by_staff_id=$3,reviewed_at=now() WHERE id=$1").bind(id).bind(if approve{"approved"}else{"rejected"}).bind(c.staff).execute(&mut *c.db).await?;
    c.audit(
        if approve {
            "reseller.approve"
        } else {
            "reseller.reject"
        },
        "reseller_application",
        Some(id),
        None,
        None,
    )
    .await?;
    actions::queue_job(
        c,
        "notify",
        "reseller_decision",
        json!({"customer_id":customer,"approved":approve,"web_username":username}),
        None,
    )
    .await?;
    Ok(json!({"ok":true}))
}

pub(super) async fn execute(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    // Serialize hierarchy changes so parallel requests cannot create a cycle or exceed the child cap.
    sqlx::query("SELECT id FROM shops WHERE id=$1 FOR UPDATE")
        .bind(c.shop)
        .fetch_one(&mut *c.db)
        .await?;
    match r.op {
        SaveProfile => save(c, r.body).await,
        DecideReseller => decision(c, r).await,
        AddSub | EditSub => sub(c, r).await,
        _ => Err(Failure::Unavailable),
    }
}
