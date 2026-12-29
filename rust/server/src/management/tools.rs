//! Shop-wide operations. All queue entries and their audits share the request transaction.
use super::*;

fn batch() -> Result<String> {
    let mut bytes = [0u8; 8];
    getrandom::getrandom(&mut bytes[2..]).map_err(|_| Failure::Unavailable)?;
    Ok(format!("{:012x}", u64::from_be_bytes(bytes)))
}

async fn gift(c: &mut Context<'_>, body: &Value) -> Result<Value> {
    let kind = body["audience"]
        .as_str()
        .ok_or(Failure::Invalid(vec!["audience"]))?;
    campaigns::validate_gift(kind)?;
    let amount = body["amount"]
        .as_i64()
        .filter(|n| (1000..=10000000).contains(n))
        .ok_or(Failure::Invalid(vec!["amount"]))?;
    let batch = batch()?;
    let audit = json!({"batch":batch,"amount":amount,"audience":kind});
    let mut payload = audit.clone();
    payload["cursor"] = json!(0);
    campaigns::enqueue(c, "gift", payload, &format!("gift:{batch}")).await?;
    c.audit("wallet.gift_all", "shop", Some(c.shop), None, Some(audit))
        .await?;
    Ok(json!({"batch":batch}))
}

async fn trial(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let scope = match r.body.get("scope") {
        None => "all",
        Some(Value::String(s)) if s == "all" || s == "non_buyers" => s,
        _ => return Err(Failure::Invalid(vec!["scope"])),
    };
    if r.op == ResetTrial && scope == "all" {
        let generation:i64=sqlx::query_scalar("INSERT INTO shop_settings(shop_id,key,value) VALUES($1,'trial_generation','2')
 ON CONFLICT(shop_id,key) DO UPDATE SET value=to_jsonb(coalesce(nullif(shop_settings.value::text::bigint,0),1)+1) RETURNING value::text::bigint")
 .bind(c.shop).fetch_one(&mut *c.db).await?;
        c.audit(
            "settings.update",
            "shop",
            Some(c.shop),
            None,
            Some(json!({"trial_generation":generation,"scope":scope})),
        )
        .await?;
        return Ok(json!({"generation":generation,"scope":scope}));
    }
    let (owner,generation):(i64,i64)=sqlx::query_as("WITH owner AS (SELECT CASE WHEN reseller_profile_id IS NOT NULL AND parent_id IS NOT NULL THEN parent_id ELSE id END AS id FROM shops WHERE id=$1)
 SELECT o.id::bigint, coalesce(nullif(s.value::text::bigint,0),1) FROM owner o LEFT JOIN shop_settings s ON s.shop_id=o.id AND s.key='trial_generation'").bind(c.shop).fetch_one(&mut *c.db).await?;
    let eligibility="WITH grants AS (SELECT g.id, NOT c.is_banned
 AND NOT EXISTS(SELECT FROM orders o WHERE o.shop_id=g.shop_id AND o.customer_id=g.customer_id AND o.status='completed' AND o.kind<>'trial')
 AND NOT EXISTS(SELECT FROM services s WHERE s.shop_id=g.shop_id AND s.customer_id=g.customer_id AND s.status='active' AND s.plan_id IS NULL) AS eligible
 FROM trial_grants g JOIN customers c ON c.id=g.customer_id AND c.shop_id=g.shop_id WHERE g.generation=$2
 AND (g.shop_id=$1 OR ($3 AND g.shop_id IN (SELECT id FROM shops WHERE parent_id=$1 AND reseller_profile_id IS NOT NULL))))";
    if r.op == TrialPreview {
        let sql =
            format!("{eligibility} SELECT count(*),count(*) FILTER(WHERE eligible) FROM grants");
        let (total, eligible): (i64, i64) = sqlx::query_as(&sql)
            .bind(c.shop)
            .bind(generation)
            .bind(owner == c.shop)
            .fetch_one(&mut *c.db)
            .await?;
        return Ok(json!({"generation":generation,"all":total,"non_buyers":eligible}));
    }
    let sql = format!(
        "{eligibility} UPDATE trial_grants SET generation=-id WHERE id IN (SELECT id FROM grants WHERE eligible)"
    );
    let count = sqlx::query(&sql)
        .bind(c.shop)
        .bind(generation)
        .bind(owner == c.shop)
        .execute(&mut *c.db)
        .await?
        .rows_affected();
    c.audit(
        "trial.reset_non_buyers",
        "shop",
        Some(c.shop),
        None,
        Some(json!({"scope":scope,"reset_count":count,"trial_generation":generation})),
    )
    .await?;
    Ok(json!({"generation":generation,"scope":scope,"reset_count":count}))
}

async fn prices(c: &mut Context<'_>, body: &Value) -> Result<Value> {
    let percent = body["percent"]
        .as_i64()
        .filter(|n| (-90..=90).contains(n))
        .ok_or(Failure::Invalid(vec!["percent"]))?;
    if percent == 0 {
        return Err(Failure::Rule("percent_zero"));
    }
    // Round to the nearest hundred, breaking exact half ties toward even.
    let n=sqlx::query("WITH prices AS (SELECT id,price::numeric * (100+$2::bigint) / 10000 AS units FROM plans WHERE shop_id=$1 AND is_active FOR UPDATE)
 UPDATE plans p SET price=100*(CASE WHEN mod(units,2)=0.5 THEN floor(units) ELSE round(units) END),updated_at=now() FROM prices WHERE prices.id=p.id")
 .bind(c.shop).bind(percent).execute(&mut *c.db).await?.rows_affected();
    c.audit(
        "plan.bulk_price",
        "plan",
        None,
        None,
        Some(json!({"percent":percent,"plans":n})),
    )
    .await?;
    Ok(json!({"plans":n}))
}

async fn ranking(c: &mut Context<'_>, days: i64) -> Result<Value> {
    let items:Vec<Value>=sqlx::query_scalar("WITH reps AS (
 SELECT r.id AS profile_id,r.customer_id,coalesce('@'||nullif(c.username,''),nullif(c.first_name,''),c.telegram_id::text) AS name
 FROM reseller_profiles r JOIN customers c ON c.id=r.customer_id AND c.shop_id=r.shop_id WHERE r.shop_id=$1 AND r.is_active),
 scope AS (SELECT profile_id,$1::bigint AS shop_id,customer_id FROM reps UNION ALL
 SELECT r.profile_id,s.id,NULL FROM shops s JOIN reps r ON r.profile_id=s.reseller_profile_id WHERE s.parent_id=$1),
 paid AS (SELECT profile_id,count(*) AS sales,sum(o.amount) AS revenue FROM scope r JOIN orders o ON o.shop_id=r.shop_id AND (r.customer_id IS NULL OR r.customer_id=o.customer_id)
 WHERE o.status='completed' AND o.amount>0 AND ($2::int=0 OR o.completed_at>=now()-make_interval(days=>$2)) GROUP BY profile_id),
 complaints AS (SELECT profile_id,count(*) AS complaints FROM scope r JOIN tickets t ON t.shop_id=r.shop_id AND (r.customer_id IS NULL OR r.customer_id=t.customer_id)
 WHERE t.is_complaint AND ($2=0 OR t.created_at>=now()-make_interval(days=>$2)) GROUP BY profile_id),
 stats AS (SELECT profile_id,name,coalesce(sales,0) sales,coalesce(revenue,0) revenue,coalesce(complaints,0) complaints
 FROM reps LEFT JOIN paid USING(profile_id) LEFT JOIN complaints USING(profile_id)),
 scores AS (SELECT *,greatest(0,sales*10+floor(revenue/100000)-complaints*20) AS score FROM stats)
 SELECT row_to_json(t) FROM (SELECT *,row_number() OVER (ORDER BY score DESC,complaints,sales DESC,profile_id) AS rank FROM scores)t ORDER BY rank")
 .bind(c.shop).bind(days.clamp(0,365) as i32).fetch_all(&mut *c.db).await?;
    Ok(json!({"items":items}))
}

async fn services(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let (mode, value, panel) = if r.op == ServicePreview {
        (
            r.query.get("mode").map_or("days", String::as_str),
            r.number("value", 1)?,
            r.query
                .get("panel_id")
                .map(|_| r.number("panel_id", 0))
                .transpose()?,
        )
    } else {
        let body = r.body;
        (
            body["mode"]
                .as_str()
                .ok_or(Failure::Invalid(vec!["mode"]))?,
            body["value"]
                .as_i64()
                .ok_or(Failure::Invalid(vec!["value"]))?,
            if body["panel_id"].is_null() {
                None
            } else {
                Some(
                    body["panel_id"]
                        .as_i64()
                        .ok_or(Failure::Invalid(vec!["panel_id"]))?,
                )
            },
        )
    };
    if !matches!(mode, "days" | "gb") {
        return Err(Failure::Invalid(vec!["mode"]));
    }
    if !(1..=if mode == "days" { 3650 } else { 100000 }).contains(&value) {
        return Err(Failure::Rule("invalid_gift_value"));
    }
    if let Some(id) = panel
        && !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM panels WHERE id=$1 AND shop_id=$2)",
        )
        .bind(id)
        .bind(c.shop)
        .fetch_one(&mut *c.db)
        .await?
    {
        return Err(Failure::PartnerMissing("panel_not_found"));
    }
    let mut targets:Vec<Value>=sqlx::query_scalar("SELECT CASE WHEN p.national_mode OR p.kind IN ('ibsng','mikrotik') THEN 'null'::jsonb ELSE
 jsonb_build_object('service_id',s.id,'mode',$2::text,
 'expected',CASE WHEN $2='days' THEN to_jsonb(s.expire_at) ELSE to_jsonb(s.data_limit) END,
 'target',CASE WHEN $2='days' THEN to_jsonb(greatest(s.expire_at,now())+$3::bigint*interval '1 day') ELSE to_jsonb(s.data_limit+$3::bigint*1073741824) END) END
 FROM services s JOIN customers c ON c.id=s.customer_id AND c.shop_id=s.shop_id JOIN panels p ON p.id=s.panel_id AND p.shop_id=s.shop_id
 WHERE s.shop_id=$1 AND s.status='active' AND NOT s.is_trial AND NOT c.is_banned AND c.telegram_id>0 AND p.is_active
 AND ($4::bigint IS NULL OR p.id=$4) AND CASE WHEN $2='days' THEN s.expire_at IS NOT NULL ELSE s.data_limit>0 END ORDER BY s.id LIMIT 1001")
 .bind(c.shop).bind(mode).bind(value).bind(panel).fetch_all(&mut *c.db).await?;
    if targets.len() > 1000 {
        return Err(Failure::Rule("too_many_services"));
    }
    targets.retain(|t| !t.is_null());
    if r.op == ServicePreview {
        return Ok(json!({"count":targets.len(),"limit":1000}));
    }
    targets.iter_mut().for_each(timestamps::row);
    let batch = format!("web:{}", batch()?);
    let queued=sqlx::query("INSERT INTO jobs(shop_id,queue,kind,payload,status,attempts,max_attempts,dedupe_key,run_at,created_at,updated_at)
 SELECT $1,'bulk','service',jsonb_strip_nulls(jsonb_build_object('service_id',t->'service_id','action','extend','gift_target',t,'staff_id',$3::bigint,'batch',$4::text,'_cid',$5::text)),
 'queued',0,5,'bulk:'||$4||':'||(t->>'service_id'),now(),now(),now() FROM jsonb_array_elements($2::jsonb) t ON CONFLICT(dedupe_key) DO NOTHING")
 .bind(c.shop).bind(Value::Array(targets)).bind(c.staff).bind(&batch).bind(c.cid).execute(&mut *c.db).await?.rows_affected();
    c.audit("service.bulk_extend","service",None,None,Some(json!({"source":"web","count":queued,"batch":batch,"mode":mode,"value":value,"panel_id":panel}))).await?;
    Ok(json!({"queued":queued,"batch":batch}))
}

pub(super) async fn execute(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    match r.op {
        GiftPreview => {
            campaigns::gift_count(c, r.query.get("audience").map_or("all", String::as_str)).await
        }
        SendGift => gift(c, r.body).await,
        TrialPreview | ResetTrial => trial(c, r).await,
        PlanPrices => prices(c, r.body).await,
        Ranking => ranking(c, r.number("days", 30)?).await,
        ServicePreview | ServiceGift => services(c, r).await,
        Unpin => {
            campaigns::enqueue(
                c,
                "unpin",
                json!({"all":true}),
                &format!("unpin:{}:{}", c.shop, batch()?),
            )
            .await?;
            c.audit("broadcast.unpin_all", "shop", None, None, None)
                .await?;
            Ok(json!({"ok":true}))
        }
        _ => unreachable!(),
    }
}
