use super::*;
use pauru_server::{queue, wallet};
use sqlx::{Acquire, Postgres, Transaction};

type Tx<'a> = Transaction<'a, Postgres>;
type Decision = Option<&'static str>;

// The incoming funds survive a business rejection. Infrastructure failures
// propagate to the outer transaction and roll back the entire review.
pub(super) async fn fulfill(tx: &mut Tx<'_>, shop: i64, id: i64) -> Result<bool> {
    let (customer,order,provider,amount):(i64,i64,String,i64)=sqlx::query_as(
        "SELECT customer_id,order_id,provider,amount FROM payments WHERE id=$1 AND shop_id=$2 AND purpose='order' AND order_id IS NOT NULL AND status='paid' AND fulfilled_at IS NULL FOR UPDATE")
        .bind(id).bind(shop).fetch_optional(&mut **tx).await?.ok_or(Failure::Conflict("order_settlement_required"))?;
    wallet::apply(
        tx,
        shop,
        customer,
        amount,
        wallet::Operation::Topup {
            provider: &provider,
            payment: id,
        },
    )
    .await
    .map_err(|_| Failure::Unavailable)?;
    let mut save = tx.begin().await?;
    let error = settle(&mut save, shop, customer, order).await?;
    if error.is_some() {
        save.rollback().await?;
    } else {
        save.commit().await?;
    }
    sqlx::query("UPDATE payments SET fulfilled_at=now(),updated_at=now(),claim_token=NULL,lease_until=NULL,attempts=attempts+1 WHERE id=$1 AND shop_id=$2")
        .bind(id).bind(shop).execute(&mut **tx).await?;
    let payload =
        json!({"payment_id":id,"order_settled":error.is_none(),"order_error":error,"bonus":0});
    queue::enqueue(
        tx,
        queue::Job {
            shop: Some(shop),
            queue: "notify",
            kind: "payment_fulfilled",
            payload: &payload,
            dedupe: Some(&format!("payment:{id}:notify")),
            maximum: 8,
            delay_seconds: 0.,
        },
        None,
    )
    .await?
    .ok_or(Failure::Unavailable)?;
    Ok(error.is_none())
}

pub(crate) async fn settle(tx: &mut Tx<'_>, shop: i64, customer: i64, id: i64) -> Result<Decision> {
    let order:Option<Value>=sqlx::query_scalar("SELECT to_jsonb(o) FROM orders o WHERE id=$1 AND shop_id=$2 AND customer_id=$3 AND status='pending' AND (expires_at IS NULL OR expires_at>clock_timestamp()) FOR UPDATE")
        .bind(id).bind(shop).bind(customer).fetch_optional(&mut **tx).await?;
    let Some(o) = order else {
        return Ok(Some("order_expired"));
    };
    let mut panel = None;
    if let Some(service) = o["service_id"].as_i64() {
        let row:Option<(Option<i64>,Option<Value>)>=sqlx::query_as("SELECT panel_id,pause_state FROM services WHERE shop_id=$1 AND customer_id=$2 AND id=$3 FOR UPDATE")
            .bind(shop).bind(customer).bind(service).fetch_optional(&mut **tx).await?;
        let Some((pid, pause)) = row else {
            return Ok(Some("service_not_found"));
        };
        if crate::commerce::truthy(&pause.unwrap_or_default()["until"]) {
            return Ok(Some("service_not_found"));
        }
        panel = pid;
    }
    if crate::commerce::truthy(&o["params"]["metered"]) {
        let days = if matches!(
            o["kind"].as_str(),
            Some("purchase" | "trial" | "account_purchase")
        ) {
            3
        } else {
            7
        };
        let blocked:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM reseller_profiles r WHERE r.shop_id=$1 AND r.customer_id=$2 AND
            (r.suspended_at IS NOT NULL OR (r.billing_mode IN ('usage','hourly') AND r.billing_debt>0
            AND EXISTS(SELECT FROM shop_settings WHERE shop_id=$1 AND key='credit_monthly' AND value::jsonb='true')
            AND EXISTS(SELECT FROM credit_months m WHERE m.profile_id=r.id AND m.remaining>0 AND m.due<=statement_timestamp()-make_interval(days=>$3)))))")
          .bind(shop).bind(customer).bind(days).fetch_one(&mut **tx).await?;
        if blocked {
            return Ok(Some("credit_overdue"));
        }
    }
    let amount = o["amount"]
        .as_i64()
        .filter(|v| *v >= 0)
        .ok_or(Failure::Unavailable)?;
    if let Err(e) = wallet::apply(tx, shop, customer, amount, wallet::Operation::Charge(id)).await {
        if matches!(
            e,
            pauru_server::ledger::Error::Rule(pauru_core::ledger::Error::Insufficient(..))
        ) {
            return Ok(Some("insufficient_balance"));
        }
        return Err(Failure::Unavailable);
    }
    let owner:i64=sqlx::query_scalar("SELECT coalesce(CASE WHEN reseller_profile_id IS NOT NULL THEN parent_id END,id)::bigint FROM shops WHERE id=$1").bind(shop).fetch_one(&mut **tx).await?;
    if let Some(code) = o["discount_code_id"].as_i64()
        && let Some(err) = redeem(tx, shop, customer, id, code).await?
    {
        return Ok(Some(err));
    }
    let stock = o["params"]["stock_plan_id"].as_i64();
    if let Some(plan) = o["plan_id"].as_i64() {
        let plan: Value = sqlx::query_scalar(
            "SELECT to_jsonb(p) FROM plans p WHERE id=$1 AND shop_id=$2 FOR UPDATE",
        )
        .bind(plan)
        .bind(owner)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(Failure::Conflict("plan_unavailable"))?;
        if plan["delivery"] != "stock" {
            let target = panel.or_else(|| plan["panel_id"].as_i64());
            let national: bool =
                sqlx::query_scalar("SELECT national_mode FROM panels WHERE id=$1 FOR UPDATE")
                    .bind(target)
                    .fetch_optional(&mut **tx)
                    .await?
                    .unwrap_or(false);
            if national {
                if stock.is_none() || stock!=plan["national_stock_plan_id"].as_i64() || target!=plan["panel_id"].as_i64() || !sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM plans WHERE id=$1 AND shop_id=$2 AND is_active AND delivery='stock')").bind(stock).bind(owner).fetch_one(&mut **tx).await?{
                    return Ok(Some("plan_unavailable"));
                }
            } else if stock.is_some() {
                return Ok(Some("plan_unavailable"));
            }
        }
    }
    if let Some(plan) = stock {
        let taken=sqlx::query("UPDATE stock_items SET status='reserved',order_id=$1,customer_id=$2,sold_at=NULL WHERE id=(SELECT i.id FROM stock_items i JOIN plans p ON p.id=i.plan_id AND p.shop_id=i.shop_id WHERE i.shop_id=$3 AND i.plan_id=$4 AND p.delivery='stock' AND i.status='available' ORDER BY i.id LIMIT 1 FOR UPDATE OF i SKIP LOCKED)")
            .bind(id).bind(customer).bind(owner).bind(plan).execute(&mut **tx).await?;
        if taken.rows_affected() != 1 {
            return Ok(Some("out_of_stock"));
        }
    }
    sqlx::query(
        "UPDATE orders SET status='paid',paid_at=now(),updated_at=now() WHERE id=$1 AND shop_id=$2",
    )
    .bind(id)
    .bind(shop)
    .execute(&mut **tx)
    .await?;
    let job = queue::enqueue(
        tx,
        queue::Job {
            shop: Some(shop),
            queue: "provision",
            kind: "order",
            payload: &json!({"order_id":id}),
            dedupe: Some(&format!("order:{id}:provision")),
            maximum: 6,
            delay_seconds: 0.,
        },
        None,
    )
    .await?
    .ok_or(Failure::Unavailable)?;
    if o["kind"] == "renew" && o["service_id"].is_number() {
        let (pause, due): (bool, Option<String>) =
            sqlx::query_as(include_str!("renewal_schedule.sql"))
                .bind(id)
                .fetch_one(&mut **tx)
                .await?;
        if pause || due.is_some() {
            sqlx::query("UPDATE orders SET params=(params::jsonb || jsonb_strip_nulls(jsonb_build_object('queued',true,'queued_until',$2::text::timestamptz)))::json WHERE id=$1")
                .bind(id).bind(&due).execute(&mut **tx).await?;
            sqlx::query("UPDATE jobs SET status=CASE WHEN $2 THEN 'paused' ELSE status END,run_at=coalesce($3::text::timestamptz,run_at) WHERE id=$1")
                .bind(job).bind(pause).bind(&due).execute(&mut **tx).await?;
        }
    }
    Ok(None)
}
async fn redeem(tx: &mut Tx<'_>, shop: i64, customer: i64, id: i64, code: i64) -> Result<Decision> {
    let rule:Option<(Option<i64>,bool)>=sqlx::query_as("SELECT per_customer_limit::bigint,first_purchase_only FROM discount_codes WHERE id=$1 AND shop_id=$2 FOR UPDATE")
        .bind(code).bind(shop).fetch_optional(&mut **tx).await?;
    let Some((limit, first)) = rule else {
        return Ok(Some("discount_used_up"));
    };
    if let Some(limit) = limit.filter(|n| *n > 0) {
        let used: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM discount_redemptions WHERE customer_id=$1 AND code_id=$2",
        )
        .bind(customer)
        .bind(code)
        .fetch_one(&mut **tx)
        .await?;
        if used >= limit {
            return Ok(Some("discount_already_used"));
        }
    }
    if first && sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM orders WHERE customer_id=$1 AND id<>$2 AND status IN ('paid','provisioning','completed') AND (amount>0 OR code_discount>0))").bind(customer).bind(id).fetch_one(&mut **tx).await?{return Ok(Some("discount_first_purchase_only"));}
    if sqlx::query("UPDATE discount_codes SET used_count=used_count+1 WHERE id=$1 AND (max_uses IS NULL OR used_count<max_uses)").bind(code).execute(&mut **tx).await?.rows_affected()==0{return Ok(Some("discount_used_up"));}
    sqlx::query("INSERT INTO discount_redemptions(shop_id,code_id,customer_id,order_id,amount,created_at) SELECT shop_id,discount_code_id,customer_id,id,code_discount,now() FROM orders WHERE id=$1").bind(id).execute(&mut **tx).await?;
    Ok(None)
}

pub(super) async fn record(
    db: &mut Tx<'_>,
    shop: i64,
    staff: i64,
    r: Request<'_>,
) -> Result<Value> {
    #[derive(serde::Deserialize, serde::Serialize)]
    struct Collection {
        provider: String,
        amount: i64,
        reference: Option<String>,
        note: Option<String>,
    }
    let b: Collection =
        serde_json::from_value(r.body.clone()).map_err(|_| Failure::Invalid(vec![]))?;
    if !(1..=1_000_000_000_000).contains(&b.amount)
        || b.reference
            .as_ref()
            .is_some_and(|s| s.chars().count() > 128)
        || b.note.as_ref().is_some_and(|s| s.chars().count() > 255)
    {
        return Err(Failure::Invalid(vec![]));
    }
    if !matches!(
        b.provider.as_str(),
        "card"
            | "zarinpal"
            | "stars"
            | "usdt_trc20"
            | "trx"
            | "ton"
            | "usdt_ton"
            | "nowpayments"
            | "plisio"
            | "zibal"
            | "aqayepardakht"
            | "tetra98"
            | "variza"
            | "bbc"
            | "cardpay"
            | "abangateway"
            | "blupal"
            | "tronado"
            | "cubepay"
            | "atlaspay"
            | "tonpay"
            | "rialit"
            | "tetraminator"
    ) {
        return Err(Failure::Rule("unknown_provider"));
    }
    let memo = b
        .note
        .as_deref()
        .filter(|v| !v.is_empty())
        .or(b.reference.as_deref().filter(|v| !v.is_empty()))
        .unwrap_or(&b.provider);
    let journal = wallet::record_settlement(db, shop, &b.provider, b.amount, staff, memo)
        .await
        .map_err(|_| Failure::Unavailable)?;
    let id:i64=sqlx::query_scalar("INSERT INTO settlements(shop_id,provider,amount,reference,note,staff_id,journal_id,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,now()) RETURNING id").bind(shop).bind(&b.provider).bind(b.amount).bind(&b.reference).bind(&b.note).bind(staff).bind(journal).fetch_one(&mut **db).await?;
    Context {
        db,
        shop,
        staff,
        cid: r.cid,
    }
    .audit(
        "settlement.record",
        "settlement",
        Some(id),
        None,
        Some(json!(b)),
    )
    .await?;
    Ok(json!({"id":id}))
}
