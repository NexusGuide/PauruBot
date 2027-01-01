//! Audience selection is shared by previews and durable retry snapshots.
//! A wallet credit is not an advertisement, so marketing filters are opt-in here.
use super::*;
use pauru_server::queue;

pub(super) async fn enqueue(
    c: &mut Context<'_>,
    kind: &str,
    payload: Value,
    key: &str,
) -> Result<i64> {
    queue::enqueue(
        c.db,
        queue::Job {
            shop: Some(c.shop),
            queue: "broadcast",
            kind,
            payload: &payload,
            dedupe: Some(key),
            maximum: 8,
            delay_seconds: 0.,
        },
        c.cid,
    )
    .await?
    .ok_or(Failure::Conflict("duplicate_job"))
}

const PURCHASE: &str =
    "(EXISTS(SELECT FROM services WHERE shop_id=$1 AND customer_id=c.id AND NOT is_trial)
 OR EXISTS(SELECT FROM panel_accounts WHERE shop_id=$1 AND customer_id=c.id)
 OR EXISTS(SELECT FROM stock_items WHERE shop_id=$1 AND customer_id=c.id AND status='sold'))";

fn audience(a: &Value, marketing: bool) -> Result<String> {
    let mut kind = a["kind"].as_str().unwrap_or("all");
    if a["resellers_only"] == true {
        kind = "resellers"
    } else if a["buyers_only"] == true && kind == "all" {
        kind = "buyers"
    }
    let predicate=match kind {
 "all"=>"true",
 "resellers"=>"EXISTS(SELECT FROM reseller_profiles WHERE shop_id=$1 AND customer_id=c.id AND is_active AND suspended_at IS NULL)",
 "buyers"|"never_bought"=>PURCHASE,
 "account_buyers"=>"EXISTS(SELECT FROM panel_accounts WHERE shop_id=$1 AND customer_id=c.id)",
 "active"=>"EXISTS(SELECT FROM services WHERE shop_id=$1 AND customer_id=c.id AND NOT is_trial AND status='active')",
 "inactive"=>"EXISTS(SELECT FROM services WHERE shop_id=$1 AND customer_id=c.id AND status<>'deleted')
 AND NOT EXISTS(SELECT FROM services WHERE shop_id=$1 AND customer_id=c.id AND online_at>=now()-interval '7 days')",
 "panel" if marketing=>"EXISTS(SELECT FROM services s JOIN panels p ON p.id=s.panel_id WHERE p.shop_id=$1 AND s.shop_id=$1 AND s.customer_id=c.id AND NOT s.is_trial AND s.status<>'deleted' AND s.panel_id=($2::jsonb->>'panel_id')::bigint)",
 "idle" if marketing=>"coalesce(c.last_seen_at,c.created_at)<now()-make_interval(days=>greatest(1,($2::jsonb->>'idle_days')::int))",
 _=>return Err(Failure::Invalid(vec![if marketing {"kind"}else{"audience"}]))
 };
    let exclude = if kind == "never_bought" { "NOT" } else { "" };
    let mut sql = format!(
        "FROM customers c WHERE c.shop_id=$1 AND NOT c.is_banned AND c.blocked_bot_at IS NULL
 AND c.telegram_id > -1000000000000000 AND {exclude} ({predicate})"
    );
    if marketing {
        sql.push_str(" AND NOT c.marketing_opt_out AND NOT c.broadcast_unreachable
 AND (nullif($2::jsonb->>'locale','') IS NULL OR c.locale IS NULL OR c.locale=$2::jsonb->>'locale')")
    }
    Ok(sql)
}
pub(super) fn validate_gift(kind: &str) -> Result<()> {
    audience(&json!({"kind":kind}), false).map(drop)
}
pub(super) async fn gift_count(c: &mut Context<'_>, kind: &str) -> Result<Value> {
    let sql = format!(
        "SELECT count(*) {}",
        audience(&json!({"kind":kind}), false)?
    );
    let count: i64 = sqlx::query_scalar(&sql)
        .bind(c.shop)
        .fetch_one(&mut *c.db)
        .await?;
    Ok(json!({"count":count}))
}

fn flag(r: Request<'_>, key: &'static str) -> Result<bool> {
    match r.query.get(key).map(|s| s.to_ascii_lowercase()).as_deref() {
        None | Some("false" | "0" | "off" | "no" | "n" | "f") => Ok(false),
        Some("true" | "1" | "on" | "yes" | "y" | "t") => Ok(true),
        _ => Err(Failure::Invalid(vec![key])),
    }
}
async fn preview(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let targeted = r.op == TargetAudience;
    let kind = r
        .query
        .get("kind")
        .map(String::as_str)
        .or((!targeted).then_some("all"))
        .ok_or(Failure::Invalid(vec!["kind"]))?;
    let locale = r.query.get("locale");
    let days = r.number("idle_days", 1)?;
    if targeted && locale.is_some_and(|s| s.chars().count() > 8) {
        return Err(Failure::Invalid(vec!["locale"]));
    }
    if !(if targeted {
        1..=365
    } else {
        -1000000..=1000000
    })
    .contains(&days)
    {
        return Err(Failure::Invalid(vec!["idle_days"]));
    }
    let a = json!({"kind":kind,"panel_id":r.number("panel_id",0)?,"idle_days":days,"locale":locale,
 "resellers_only":!targeted && flag(r,"resellers_only")?,"buyers_only":!targeted && flag(r,"buyers_only")?});
    validate_kind(kind)?;
    let sql = format!("SELECT count(*) {}", audience(&a, true)?);
    let reachable: i64 = sqlx::query_scalar(&sql)
        .bind(c.shop)
        .bind(a)
        .fetch_one(&mut *c.db)
        .await?;
    Ok(json!({"reachable":reachable}))
}
fn validate_kind(kind: &str) -> Result<()> {
    audience(&json!({"kind":kind}), true).map(drop)
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct Draft {
    text: String,
    buttons: Vec<Value>,
    resellers_only: bool,
    buyers_only: bool,
    locale: Option<String>,
    scheduled_at: Option<String>,
    panel_id: Option<i64>,
    idle_days: Option<i64>,
    pin: bool,
    pin_hours: i64,
}

async fn start(c: &mut Context<'_>, id: i64, scheduled: bool) -> Result<()> {
    let job = enqueue(
        c,
        "run",
        json!({"broadcast_id":id,"run":0}),
        &format!("broadcast:{id}"),
    )
    .await?;
    if scheduled {
        sqlx::query("UPDATE jobs SET run_at=b.scheduled_at FROM broadcasts b WHERE jobs.id=$1 AND b.id=$2 AND b.shop_id=$3").bind(job).bind(id).bind(c.shop).execute(&mut *c.db).await?;
    }
    Ok(())
}

fn draft(r: Request<'_>) -> Result<(Draft, &str)> {
    let d: Draft = serde_json::from_value(r.body.clone()).map_err(|_| Failure::Invalid(vec![]))?;
    let kind = match r.body.get("kind") {
        None if matches!(r.op, SendBroadcast | TestBroadcast) => "all",
        Some(Value::String(k)) => k.as_str(),
        _ => return Err(Failure::Invalid(vec!["kind"])),
    };
    validate_kind(kind)?;
    if r.op == SendTargeted
        && ((d.resellers_only && kind != "resellers") || (d.buyers_only && kind != "buyers"))
    {
        return Err(Failure::Rule("audience_conflict"));
    }
    if !(1..=4000).contains(&d.text.chars().count()) {
        return Err(Failure::Invalid(vec!["text"]));
    }
    if d.buttons.len() > 6 || !d.buttons.iter().all(growth::valid_button) {
        return Err(Failure::Rule("bad_button"));
    }
    if d.locale.as_ref().is_some_and(|v| v.chars().count() > 8) {
        return Err(Failure::Invalid(vec!["locale"]));
    }
    if !(0..=720).contains(&d.pin_hours) {
        return Err(Failure::Invalid(vec!["pin_hours"]));
    }
    Ok((d, kind))
}
pub(super) fn test_draft(r: Request<'_>) -> Result<(String, Vec<Value>)> {
    let (d, _) = draft(r)?;
    Ok((d.text, d.buttons))
}

async fn create(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let (d, kind) = draft(r)?;
    if let Some(date) = &d.scheduled_at {
        let valid:bool=sqlx::query_scalar("SELECT CASE WHEN $1::text ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}[Tt ][0-9]{2}:[0-9]{2}(:[0-9]{2}([.][0-9]+)?)?([Zz]|[+-][0-9]{2}:?[0-9]{2})$'
 AND pg_input_is_valid($1,'timestamptz') THEN $1::text::timestamptz>now() AND $1::text::timestamptz<=now()+interval '60 days' ELSE false END").bind(date).fetch_one(&mut *c.db).await?;
        if !valid {
            return Err(Failure::Rule("schedule_invalid"));
        }
    }
    let mut a = json!({"kind":kind,"locale":d.locale,"resellers_only":d.resellers_only,"buyers_only":d.buyers_only});
    if kind == "panel" {
        let ok: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT FROM panels WHERE shop_id=$1 AND id=$2)")
                .bind(c.shop)
                .bind(d.panel_id)
                .fetch_one(&mut *c.db)
                .await?;
        if !ok {
            return Err(Failure::Rule("panel_required"));
        }
        a["panel_id"] = json!(d.panel_id);
    }
    if kind == "idle" {
        a["idle_days"] = json!(
            d.idle_days
                .filter(|n| (1..=365).contains(n))
                .ok_or(Failure::Rule("idle_days_invalid"))?
        )
    }
    if d.pin {
        a["pin"] = json!(true);
        a["pin_hours"] = json!(d.pin_hours);
    }
    let sql=format!("WITH b AS (INSERT INTO broadcasts(shop_id,created_by_staff_id,text,buttons,audience,status,total,sent,failed,cursor,created_at,updated_at,scheduled_at)
 VALUES($1,$2,$3,$4,$5,'queued',0,0,0,0,now(),now(),$6::text::timestamptz) RETURNING {}) SELECT row_to_json(b) FROM b",growth::FIELDS);
    let mut row: Value = sqlx::query_scalar(&sql)
        .bind(c.shop)
        .bind(c.staff)
        .bind(d.text)
        .bind(json!(d.buttons))
        .bind(a)
        .bind(&d.scheduled_at)
        .fetch_one(&mut *c.db)
        .await?;
    timestamps::row(&mut row);
    let id = row["id"].as_i64().ok_or(Failure::Unavailable)?;
    start(c, id, d.scheduled_at.is_some()).await?;
    c.audit(
        "broadcast.queued",
        "broadcast",
        Some(id),
        None,
        d.scheduled_at
            .map(|_| json!({"scheduled_at":row["scheduled_at"]})),
    )
    .await?;
    Ok(row)
}

async fn retry(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let group = r
        .query
        .get("group")
        .map(String::as_str)
        .filter(|g| matches!(*g, "both" | "failed" | "unknown"))
        .ok_or(Failure::Invalid(vec!["group"]))?;
    let source = r.id.ok_or(Failure::NotFound)?;
    let (status, mut a): (String, Value) = sqlx::query_as(
        "SELECT status::text,audience FROM broadcasts WHERE shop_id=$1 AND id=$2 FOR UPDATE",
    )
    .bind(c.shop)
    .bind(source)
    .fetch_optional(&mut *c.db)
    .await?
    .ok_or(Failure::NotFound)?;
    if status != "done" || !a.is_object() || !a["retry_of"].is_null() || !a["retry_id"].is_null() {
        return Err(Failure::Conflict("broadcast_retry_unavailable"));
    }
    let scope = audience(&a, true)?;
    a["retry_of"] = json!(source);
    a["retry_group"] = json!(group);
    let id:i64=sqlx::query_scalar("INSERT INTO broadcasts(shop_id,created_by_staff_id,text,buttons,audience,source_chat_id,source_message_id,status,total,sent,failed,cursor,created_at,updated_at)
 SELECT shop_id,$3,text,buttons,$4,source_chat_id,source_message_id,'queued',0,0,0,0,now(),now() FROM broadcasts WHERE shop_id=$1 AND id=$2 RETURNING id::bigint")
 .bind(c.shop).bind(source).bind(c.staff).bind(&a).fetch_one(&mut *c.db).await?;
    let sql=format!("INSERT INTO broadcast_recipients(broadcast_id,customer_id,reason) SELECT $3,c.id,'target' {scope}
 AND EXISTS(SELECT FROM broadcast_recipients br WHERE br.customer_id=c.id AND br.broadcast_id=$4 AND
 (($5<>'unknown' AND br.reason IN ('failed','blocked','deleted')) OR ($5<>'failed' AND br.reason='unknown')))");
    let n = sqlx::query(&sql)
        .bind(c.shop)
        .bind(a)
        .bind(id)
        .bind(source)
        .bind(group)
        .execute(&mut *c.db)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(Failure::Conflict("broadcast_retry_unavailable"));
    }
    sqlx::query("UPDATE broadcasts SET audience=audience::jsonb||jsonb_build_object('retry_id',$3::bigint),updated_at=now() WHERE shop_id=$1 AND id=$2").bind(c.shop).bind(source).bind(id).execute(&mut *c.db).await?;
    start(c, id, false).await?;
    c.audit(
        "broadcast.retry",
        "broadcast",
        Some(id),
        None,
        Some(json!({"source":source,"group":group})),
    )
    .await?;
    Ok(json!({"id":id}))
}
pub(super) async fn execute(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    match r.op {
        Audience | TargetAudience => preview(c, r).await,
        SendBroadcast | SendTargeted => create(c, r).await,
        RetryBroadcast => retry(c, r).await,
        _ => unreachable!(),
    }
}
