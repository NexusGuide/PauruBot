//! Tenant-scoped customer changes and order recovery.
use super::*;
use pauru_server::{ledger, queue, wallet};
use sqlx::Connection;

fn nonce() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes).map_err(|_| Failure::Unavailable)?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}
fn optional<'a>(body: &'a Value, key: &'static str, max: usize) -> Result<Option<&'a str>> {
    if body[key].is_null() {
        return Ok(None);
    }
    let v = body[key]
        .as_str()
        .filter(|s| s.chars().count() <= max && !s.contains('\0'))
        .ok_or(Failure::Invalid(vec![key]))?;
    Ok(Some(v))
}
pub(super) async fn queue_job(
    c: &mut Context<'_>,
    name: &str,
    kind: &str,
    payload: Value,
    key: Option<&str>,
) -> Result<()> {
    queue::enqueue(
        c.db,
        queue::Job {
            shop: Some(c.shop),
            queue: name,
            kind,
            payload: &payload,
            dedupe: key,
            maximum: 8,
            delay_seconds: 0.,
        },
        c.cid,
    )
    .await?;
    Ok(())
}
async fn create(c: &mut Context<'_>, body: &Value) -> Result<Value> {
    let telegram = body["telegram_id"]
        .as_i64()
        .filter(|id| (10000..=10_000_000_000_000).contains(id))
        .ok_or(Failure::Invalid(vec!["telegram_id"]))?;
    let user = optional(body, "username", 64)?
        .map(|s| s.trim_start_matches('@'))
        .filter(|s| !s.is_empty());
    let first = optional(body, "first_name", 128)?;
    let id:i64=sqlx::query_scalar("INSERT INTO customers(shop_id,telegram_id,username,first_name,tags,is_banned,referral_rewarded,last_seen_at,created_at)
 VALUES($1,$2,$3,$4,'[]',false,false,now(),now()) ON CONFLICT(shop_id,telegram_id) DO NOTHING RETURNING id")
 .bind(c.shop).bind(telegram).bind(user).bind(first).fetch_optional(&mut *c.db).await?.ok_or(Failure::Conflict("customer_exists"))?;
    c.audit("customer.created", "customer", Some(id), None, None)
        .await?;
    Ok(json!({"id":id}))
}
async fn remove(c: &mut Context<'_>, id: i64) -> Result<Value> {
    let (before,busy):(Value,bool)=sqlx::query_as("SELECT jsonb_build_object('telegram_id',telegram_id,'name',coalesce('@'||nullif(username,''),nullif(first_name,''),telegram_id::text)),
 EXISTS(SELECT FROM orders WHERE customer_id=c.id) OR EXISTS(SELECT FROM payments WHERE customer_id=c.id)
 OR EXISTS(SELECT FROM services WHERE customer_id=c.id) OR EXISTS(SELECT FROM ledger_accounts WHERE customer_id=c.id)
 FROM customers c WHERE shop_id=$1 AND id=$2 FOR UPDATE").bind(c.shop).bind(id).fetch_optional(&mut *c.db).await?.ok_or(Failure::NotFound)?;
    if busy {
        return Err(Failure::Conflict("customer_has_history"));
    }
    c.audit("customer.deleted", "customer", Some(id), Some(before), None)
        .await?;
    sqlx::query("DELETE FROM customers WHERE shop_id=$1 AND id=$2")
        .bind(c.shop)
        .bind(id)
        .execute(&mut *c.db)
        .await?;
    Ok(json!({"ok":true}))
}

async fn adjust(c: &mut Context<'_>, id: i64, body: &Value) -> Result<Value> {
    let delta = body["delta"]
        .as_i64()
        .filter(|n| *n != 0 && n.unsigned_abs() <= 100_000_000_000)
        .ok_or(Failure::Invalid(vec!["delta"]))?;
    let memo = optional(body, "memo", 200)?
        .filter(|s| s.chars().count() >= 2)
        .ok_or(Failure::Invalid(vec!["memo"]))?;
    let request = match body.get("request_id") {
        None => nonce()?,
        Some(_) => optional(body, "request_id", 64)?
            .filter(|v| !v.is_empty())
            .ok_or(Failure::Invalid(vec!["request_id"]))?
            .to_owned(),
    };
    let notify = match body.get("notify") {
        None => true,
        Some(Value::Bool(b)) => *b,
        _ => return Err(Failure::Invalid(vec!["notify"])),
    };
    let key = format!("adjust:web:{}:{id}:{request}", c.shop);
    let actor = format!("staff:{}", c.staff);
    let mut tx = c.db.begin().await?;
    let posted = wallet::apply(
        &mut tx,
        c.shop,
        id,
        delta,
        wallet::Operation::Adjustment {
            key: &key,
            actor: &actor,
            memo: Some(memo),
        },
    )
    .await
    .map_err(|e| match e {
        ledger::Error::Rule(pauru_core::ledger::Error::Insufficient(..)) => Failure::Insufficient,
        ledger::Error::InvalidAccount => Failure::NotFound,
        ledger::Error::ReplayConflict => Failure::Conflict("request_conflict"),
        _ => Failure::Unavailable,
    })?
    .ok_or(Failure::Unavailable)?;
    tx.commit().await?;
    // A replay must not create another audit event or another Telegram notification.
    if posted.created {
        c.audit(
            "wallet.adjust",
            "customer",
            Some(id),
            None,
            Some(json!({"delta":delta,"memo":memo})),
        )
        .await?;
        if notify {
            queue_job(
                c,
                "notify",
                "wallet_adjusted",
                json!({"customer_id":id,"delta":delta}),
                None,
            )
            .await?
        }
    }
    let balance = wallet::balance(c.db, c.shop, id)
        .await
        .map_err(|_| Failure::Unavailable)?;
    Ok(json!({"balance":balance}))
}

async fn ban(c: &mut Context<'_>, ids: &[i64], banned: bool, reason: Option<&str>) -> Result<()> {
    let reason = if banned { reason } else { None };
    // Lock in ID order, record all state transitions and enqueue only the services
    // whose customer's ban actually changed. Never re-enable a manually disabled service.
    let sql="WITH old AS MATERIALIZED (SELECT id,is_banned,ban_reason FROM customers WHERE shop_id=$1 AND id=ANY($2) ORDER BY id FOR UPDATE),
 changed AS (UPDATE customers c SET is_banned=$3,ban_reason=$4 FROM old WHERE c.id=old.id
 RETURNING c.id,c.is_banned,c.ban_reason,old.is_banned AS was_banned,old.ban_reason AS was_reason),
 logs AS (INSERT INTO audit_log(shop_id,actor_type,actor_id,action,entity,entity_id,before,after,created_at,correlation_id)
 SELECT $1,'staff',$5,CASE WHEN $3 THEN 'customer.ban' ELSE 'customer.unban' END,'customer',id,
 jsonb_build_object('is_banned',was_banned,'ban_reason',was_reason),jsonb_build_object('is_banned',is_banned,'ban_reason',ban_reason),now(),$6 FROM changed)
 INSERT INTO jobs(shop_id,queue,kind,payload,status,attempts,max_attempts,dedupe_key,run_at,created_at,updated_at)
 SELECT $1,'bulk','service',jsonb_strip_nulls(jsonb_build_object('service_id',s.id,'action',CASE WHEN $3 THEN 'disable' ELSE 'enable' END,'reason','ban','owner',s.customer_id,'_cid',$6::text)),
 'queued',0,8,'ban:'||s.id||':'||CASE WHEN $3 THEN '1' ELSE '0' END||':'||$7,now(),now(),now()
 FROM services s JOIN changed c ON c.id=s.customer_id WHERE s.shop_id=$1 AND c.was_banned<>c.is_banned
 AND coalesce((SELECT value::text::boolean FROM shop_settings WHERE shop_id=$1 AND key='ban_disables_services'),true)
 AND CASE WHEN $3 THEN s.status IN ('active','on_hold','limited') ELSE s.status='disabled' AND s.disabled_reason IN ('ban','shop_hold') END";
    sqlx::query(sql)
        .bind(c.shop)
        .bind(ids)
        .bind(banned)
        .bind(reason)
        .bind(c.staff)
        .bind(c.cid)
        .bind(nonce()?)
        .execute(&mut *c.db)
        .await?;
    Ok(())
}
async fn bulk(c: &mut Context<'_>, body: &Value, can_write: bool) -> Result<Value> {
    let ids: Vec<i64> =
        serde_json::from_value(body["ids"].clone()).map_err(|_| Failure::Invalid(vec!["ids"]))?;
    if !(1..=1000).contains(&ids.len()) {
        return Err(Failure::Invalid(vec!["ids"]));
    }
    let action = body["action"]
        .as_str()
        .ok_or(Failure::Invalid(vec!["action"]))?;
    if matches!(action, "tag" | "untag" | "message") && !can_write {
        return Err(Failure::Forbidden);
    }
    let reason = optional(body, "reason", 255)?;
    let tag = optional(body, "tag", 24)?;
    let text = optional(body, "text", 3500)?;
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM customers WHERE shop_id=$1 AND id=ANY($2) ORDER BY id FOR UPDATE",
    )
    .bind(c.shop)
    .bind(ids)
    .fetch_all(&mut *c.db)
    .await?;
    match action {
        "ban" | "unban" => ban(c, &ids, action == "ban", reason).await?,
        "tag" | "untag" => {
            let tag = tag
                .filter(|s| !s.is_empty())
                .ok_or(Failure::Rule("tag_required"))?;
            sqlx::query("UPDATE customers c SET tags=coalesce((SELECT jsonb_agg(item ORDER BY n) FROM
 (SELECT item,n FROM (SELECT item,n FROM jsonb_array_elements_text(coalesce(c.tags::jsonb,'[]')) WITH ORDINALITY t(item,n) WHERE item<>$3
 UNION ALL SELECT $3,9223372036854775807 WHERE $4) tags ORDER BY n LIMIT 20) ordered),'[]') WHERE shop_id=$1 AND id=ANY($2)")
 .bind(c.shop).bind(&ids).bind(tag).bind(action=="tag").execute(&mut *c.db).await?;
            c.audit(
                &format!("customer.bulk_{action}"),
                "customer",
                None,
                None,
                Some(json!({"ids":ids,"tag":tag})),
            )
            .await?;
        }
        "message" => {
            let text = text
                .filter(|v| !v.trim().is_empty())
                .ok_or(Failure::Rule("text_required"))?;
            let reply = match body.get("reply") {
                None => false,
                Some(Value::Bool(v)) => *v,
                _ => return Err(Failure::Invalid(vec!["reply"])),
            };
            queue_job(
                c,
                "notify",
                "staff_message",
                json!({"customer_ids":ids,"text":text,"reply":reply}),
                None,
            )
            .await?;
            c.audit(
                "customer.bulk_message",
                "customer",
                None,
                None,
                Some(json!({"ids":ids})),
            )
            .await?;
            return Ok(json!({"queued":ids.len()}));
        }
        _ => return Err(Failure::Invalid(vec!["action"])),
    }
    Ok(json!({"updated":ids.len()}))
}
async fn order(c: &mut Context<'_>, id: i64, r: Request<'_>) -> Result<Value> {
    let (status,waiting):(String,bool)=sqlx::query_as("SELECT status::text,CASE WHEN status='paid' AND params->>'queued'='true' AND pg_input_is_valid(params->>'queued_until','timestamptz')
 THEN (params->>'queued_until')::timestamptz>now() ELSE false END FROM orders WHERE shop_id=$1 AND id=$2 FOR UPDATE").bind(c.shop).bind(id).fetch_optional(&mut *c.db).await?.ok_or(Failure::NotFound)?;
    if waiting
        || !(matches!(status.as_str(), "paid" | "provisioning")
            || (r.op == Delivered && status == "failed"))
    {
        return Err(Failure::Conflict("not_stuck"));
    }
    if r.op == Delivered {
        let note = optional(r.body, "note", 255)?
            .filter(|s| !s.is_empty())
            .ok_or(Failure::Invalid(vec!["note"]))?;
        sqlx::query("UPDATE orders SET status='completed',params=coalesce(params::jsonb,'{}')||jsonb_build_object('manual_delivery',$3::text),updated_at=now(),completed_at=coalesce(completed_at,now()) WHERE shop_id=$1 AND id=$2").bind(c.shop).bind(id).bind(note).execute(&mut *c.db).await?;
        c.audit(
            "order.mark_delivered",
            "order",
            Some(id),
            Some(json!({"status":status})),
            Some(json!({"note":note})),
        )
        .await?;
    } else {
        let key = format!("order:{id}:provision");
        let retried=sqlx::query("UPDATE jobs SET status='queued',run_at=now(),attempts=0,finished_at=NULL,updated_at=now() WHERE shop_id=$1 AND dedupe_key=$2 AND status IN ('dead','failed')").bind(c.shop).bind(&key).execute(&mut *c.db).await?.rows_affected();
        if retried == 0 {
            queue_job(c, "provision", "order", json!({"order_id":id}), Some(&key)).await?
        }
        c.audit("order.retry", "order", Some(id), None, None)
            .await?;
    }
    let mut row:Value=sqlx::query_scalar("SELECT row_to_json(t) FROM (SELECT id,customer_id,kind,status,plan_id,service_id,base_price,reseller_discount,code_discount,amount,source,error,created_at,paid_at,completed_at FROM orders WHERE shop_id=$1 AND id=$2)t").bind(c.shop).bind(id).fetch_one(&mut *c.db).await?;
    timestamps::row(&mut row);
    Ok(json!({"order":row}))
}
pub(super) async fn execute(c: &mut Context<'_>, r: Request<'_>, can_write: bool) -> Result<Value> {
    match r.op {
        CreateCustomer => create(c, r.body).await,
        BulkCustomers => bulk(c, r.body, can_write).await,
        _ => {
            let id = r.id.ok_or(Failure::NotFound)?;
            match r.op {
                BanCustomer => {
                    let banned = r.body["banned"]
                        .as_bool()
                        .ok_or(Failure::Invalid(vec!["banned"]))?;
                    ban(c, &[id], banned, optional(r.body, "reason", 255)?).await?;
                    let sql = format!(
                        "SELECT row_to_json(t) FROM (SELECT {} FROM customers c WHERE c.shop_id=$1 AND c.id=$2)t",
                        include_str!("../customer_fields.sql")
                    );
                    let mut row: Value = sqlx::query_scalar(&sql)
                        .bind(c.shop)
                        .bind(id)
                        .fetch_optional(&mut *c.db)
                        .await?
                        .ok_or(Failure::NotFound)?;
                    timestamps::row(&mut row);
                    Ok(json!({"customer":row}))
                }
                AdjustWallet => adjust(c, id, r.body).await,
                RemoveCustomer => remove(c, id).await,
                RetryOrder | Delivered => order(c, id, r).await,
                _ => unreachable!(),
            }
        }
    }
}

pub(super) async fn reject_payment(c: &mut Context<'_>, id: i64, body: &Value) -> Result<Value> {
    let reason = match body.get("reason") {
        None => "",
        Some(v) => v
            .as_str()
            .filter(|v| v.chars().count() <= 200 && !v.contains('\0'))
            .ok_or(Failure::Invalid(vec!["reason"]))?,
    };
    let mut row:Value=sqlx::query_scalar("UPDATE payments p SET status='failed',
        reviewed_by_staff_id=$3,reviewed_at=now(),updated_at=now(),review_note=nullif($4,''),failure_reason='rejected'
        WHERE p.shop_id=$1 AND p.id=$2 AND p.status IN ('created','pending','verifying','disputed')
        RETURNING (SELECT to_jsonb(v) FROM (SELECT p.id,p.customer_id,p.order_id,p.purpose,p.provider,p.status,p.amount,p.currency,
        p.provider_amount,p.provider_currency,p.provider_tx_id,p.receipt_text,p.duplicate_of_id,p.review_note,
        p.created_at,p.paid_at,p.fulfilled_at,p.reviewed_at,p.failure_reason,p.meta->'void' AS void,
        p.meta->'late_tx' AS late_tx,p.meta->'disputed_tx' AS disputed_tx,p.meta->'disputed_amount' AS disputed_amount) v)")
        .bind(c.shop).bind(id).bind(c.staff).bind(reason).fetch_optional(&mut *c.db).await?
        .unwrap_or(Value::Null);
    if row.is_null() {
        c.owned("payments", id).await?;
        return Err(Failure::Conflict("payment_already_reviewed"));
    }
    c.audit(
        "payment.rejected",
        "payment",
        Some(id),
        None,
        Some(json!({"reason":reason})),
    )
    .await?;
    queue_job(
        c,
        "notify",
        "payment_rejected",
        json!({"payment_id":id,"reason":reason}),
        None,
    )
    .await?;
    announce_review(c, id, "rejected").await?;
    crate::commerce::payment_view(&mut row);
    Ok(timestamps::normalize(json!({"payment":row})))
}

pub(super) async fn old_receipts(c: &mut Context<'_>, body: &Value) -> Result<Value> {
    #[derive(serde::Deserialize)]
    struct Batch {
        ids: Vec<i64>,
        hours: i32,
        #[serde(default)]
        apply: bool,
    }
    let batch: Batch =
        serde_json::from_value(body.clone()).map_err(|_| Failure::Invalid(vec![]))?;
    if !(1..=25).contains(&batch.ids.len()) || !(1..=8760).contains(&batch.hours) {
        return Err(Failure::Invalid(vec!["ids", "hours"]));
    }
    let lock = if batch.apply {
        " FOR UPDATE SKIP LOCKED"
    } else {
        ""
    };
    // An invalid or timezone-free receipt timestamp cannot authorize rejection.
    let sql = format!(
        r"SELECT id FROM payments WHERE shop_id=$1 AND id=ANY($2)
        AND provider='card' AND status='verifying' AND coalesce(receipt_file_id,'')<>''
        AND coalesce(claim_token,'')='' AND lease_until IS NULL AND paid_at IS NULL
        AND fulfilled_at IS NULL AND coalesce(provider_tx_id,'')=''
        AND CASE WHEN meta->>'receipt_at' ~ '^[0-9]{{4}}-[0-9]{{2}}-[0-9]{{2}}[T ][0-9]{{2}}:[0-9]{{2}}(:[0-9]{{2}}([.][0-9]+)?)?(Z|[+-][0-9]{{2}}:?[0-9]{{2}})$'
           AND pg_input_is_valid(meta->>'receipt_at','timestamp with time zone')
           THEN (meta->>'receipt_at')::timestamptz<=now()-$3::int*interval '1 hour' ELSE false END
        ORDER BY id{lock}"
    );
    let ids: Vec<i64> = sqlx::query_scalar(&sql)
        .bind(c.shop)
        .bind(batch.ids)
        .bind(batch.hours)
        .fetch_all(&mut *c.db)
        .await?;
    if batch.apply {
        for id in &ids {
            reject_payment(c, *id, &json!({})).await?;
        }
    }
    Ok(json!({"ids":ids}))
}

pub(super) async fn announce_review(c: &mut Context<'_>, id: i64, outcome: &str) -> Result<()> {
    let label:String=sqlx::query_scalar("SELECT left(coalesce(nullif(display_name,''),nullif(username,''),'#'||id::text),96) FROM staff WHERE id=$1").bind(c.staff).fetch_one(&mut *c.db).await?;
    queue_job(
        c,
        "notify",
        "review_decided",
        json!({"payment_id":id,"outcome":outcome,"by":label}),
        None,
    )
    .await
}
