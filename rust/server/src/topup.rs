//! Fulfil one provider-confirmed wallet top-up. No external calls, no order
//! settlement. A row lock fences Python claimers until the entire commit.
use crate::{
    ledger::Error,
    queue,
    wallet::{self, Operation},
};
use pauru_core::payments::{Tier, bonus};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{PgPool, Row};

#[derive(Deserialize)]
struct Rule {
    provider: String,
    #[serde(default)]
    min_amount: i64,
    percent: i64,
    max_bonus: Option<i64>,
}
fn rules(raw: &Value) -> Result<Vec<Tier>, Error> {
    if raw.is_null() {
        return Ok(vec![]);
    }
    let rules =
        serde_json::from_value::<Vec<Rule>>(raw.clone()).map_err(|_| Error::InvalidAmount)?;
    rules
        .into_iter()
        .map(|r| {
            if r.min_amount < 0
                || !(1..=100).contains(&r.percent)
                || r.max_bonus.is_some_and(|v| v <= 0)
            {
                return Err(Error::InvalidAmount);
            }
            Ok((r.provider, r.min_amount, r.percent, r.max_bonus))
        })
        .collect()
}
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Skipped,
    NeedsBilling,
    Credited {
        amount: i64,
        bonus: i64,
        cashback: i64,
    },
}
pub async fn fulfill(pool: &PgPool, shop: i64, id: i64) -> Result<Outcome, Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION READ WRITE")
        .execute(&mut *tx)
        .await?;
    let result = apply(&mut tx, shop, id, None).await?;
    if matches!(result, Outcome::Credited { .. }) {
        tx.commit().await?;
    } else {
        tx.rollback().await?;
    }
    Ok(result)
}

pub async fn apply(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    shop: i64,
    id: i64,
    cid: Option<&str>,
) -> Result<Outcome, Error> {
    let Some((customer, provider, amount)) = sqlx::query_as::<_, (i64, String, i64)>(
        "SELECT customer_id,provider,amount FROM payments
         WHERE id=$1 AND shop_id=$2 AND purpose='topup' AND order_id IS NULL AND status='paid'
           AND fulfilled_at IS NULL AND (lease_until IS NULL OR lease_until<now())
         FOR UPDATE SKIP LOCKED",
    )
    .bind(id)
    .bind(shop)
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(Outcome::Skipped);
    };
    let config: Value = sqlx::query_scalar(
        "SELECT coalesce(jsonb_object_agg(key,value),'{}'::jsonb) FROM shop_settings
        WHERE shop_id=$1 AND key IN ('credit_monthly','credit_due_days','topup_bonus_rules','rebate_topup_percent')",
    )
    .bind(shop)
    .fetch_one(&mut **tx)
    .await?;
    let profile = sqlx::query(
        "SELECT id,billing_debt,credit_limit,floor(extract(epoch from coalesce(last_billed_at,created_at)))::bigint AS start_epoch, is_active AND (expires_at IS NULL OR expires_at>now()) AS active,
        billing_debt>0 AND credit_limit>0 AND billing_mode IN ('usage','hourly') AS has_debt
        FROM reseller_profiles WHERE shop_id=$1 AND customer_id=$2 FOR UPDATE",
    )
    .bind(shop)
    .bind(customer)
    .fetch_optional(&mut **tx)
    .await?;
    let mut settlement = None;
    let reseller = if let Some(row) = profile {
        if config["credit_monthly"] == true && row.try_get::<bool, _>("has_debt")? {
            settlement = Some((
                row.try_get::<i64, _>("id")?,
                row.try_get::<i64, _>("billing_debt")?,
                row.try_get::<i64, _>("start_epoch")?,
                row.try_get::<i64, _>("credit_limit")?,
            ));
        }
        row.try_get::<bool, _>("active")?
    } else {
        false
    };
    let tiers = rules(&config["topup_bonus_rules"])?;
    let bonus =
        i64::try_from(bonus(&provider, amount, &tiers)).map_err(|_| Error::InvalidAmount)?;
    let rate = config["rebate_topup_percent"]
        .as_i64()
        .filter(|n| !reseller && (1..=100).contains(n))
        .unwrap_or_default();
    let cashback = i64::try_from(i128::from(amount) * i128::from(rate) / 100)
        .map_err(|_| Error::InvalidAmount)?;
    wallet::apply(
        tx,
        shop,
        customer,
        amount,
        Operation::Topup {
            provider: &provider,
            payment: id,
        },
    )
    .await?;
    for (value, suffix, memo) in [
        (cashback, "cashback", format!("Top-up cashback #{id}")),
        (bonus, "bonus", format!("bonus for payment #{id}")),
    ] {
        if value > 0 {
            wallet::apply(
                tx,
                shop,
                customer,
                value,
                Operation::Reward {
                    key: &format!("payment:{id}:{suffix}"),
                    separate: false,
                    memo: Some(&memo),
                },
            )
            .await?;
        }
    }
    if let Some((profile, debt, start, limit)) = settlement {
        let days = config["credit_due_days"].as_i64().unwrap_or(7);
        if !(0..=90).contains(&days) {
            return Err(Error::InvalidAmount);
        }
        let charged = wallet::balance(tx, shop, customer).await?.clamp(0, debt);
        let after = debt - charged;
        if charged == 0 {
            // Caller must roll back the provisional credit before handing off.
            return Ok(Outcome::NeedsBilling);
        }
        let key = format!("reseller:{profile}:debt:{start}:{debt}");
        if !wallet::apply(tx, shop, customer, charged, Operation::Usage(&key))
            .await?
            .is_some_and(|p| p.created)
        {
            return Err(Error::ReplayConflict);
        }
        close_month(tx, profile, days as i32).await?;
        let over = allocate(
            tx,
            Collection {
                shop,
                profile,
                charged,
                after,
                limit,
                monthly: true,
                cid,
            },
        )
        .await?;
        sqlx::query("INSERT INTO reseller_billing_snapshots(shop_id,profile_id,period_start,period_end,used_bytes,service_hours,active_services,amount,charged,debt_after,created_at)
          SELECT shop_id,id,coalesce(last_billed_at,created_at),now(),0,0,0,0,$2,$3,now() FROM reseller_profiles WHERE id=$1").bind(profile).bind(charged).bind(after).execute(&mut **tx).await?;
        sqlx::query("UPDATE reseller_profiles SET billing_debt=$2 WHERE id=$1")
            .bind(profile)
            .bind(after)
            .execute(&mut **tx)
            .await?;
        sqlx::query(include_str!("debt_transition.sql"))
            .bind(profile)
            .bind(over)
            .bind(cid)
            .bind(id)
            .execute(&mut **tx)
            .await?;
    }
    let payload = json!({"payment_id":id,"order_settled":false,"order_error":null,"bonus":bonus});
    let key = format!("payment:{id}:notify");
    let job = queue::Job {
        shop: Some(shop),
        queue: "notify",
        kind: "payment_fulfilled",
        payload: &payload,
        dedupe: Some(&key),
        maximum: 8,
        delay_seconds: 0.,
    };
    if queue::enqueue(tx, job, cid).await?.is_none() {
        return Err(Error::ReplayConflict);
    }
    let result=sqlx::query("UPDATE payments SET fulfilled_at=now(),updated_at=now(),claim_token=NULL,
        lease_until=NULL,attempts=attempts+1 WHERE id=$1 AND shop_id=$2 AND status='paid' AND fulfilled_at IS NULL")
        .bind(id).bind(shop).execute(&mut **tx).await?;
    if result.rows_affected() != 1 {
        return Err(Error::ReplayConflict);
    }

    Ok(Outcome::Credited {
        amount,
        bonus,
        cashback,
    })
}

/// Drain a bounded page of the shared payments queue. The row locks are the
/// lease: a crash releases them and rolls back both the credit and completion.
/// A cursor lets other payments progress past rows needing metered settlement.
#[derive(Default, Debug)]
pub struct Batch {
    pub credited: usize,
    pub deferred: usize,
    pub failed: usize,
    pub next: i64,
}
pub async fn drain(pool: &PgPool, after: i64) -> Result<Batch, Error> {
    let mut batch = Batch {
        next: after,
        ..Batch::default()
    };
    for _ in 0..10 {
        let mut tx = pool.begin().await?;
        sqlx::query("SET TRANSACTION READ WRITE")
            .execute(&mut *tx)
            .await?;
        let next=sqlx::query_as::<_,(i64,i64,i64,Option<String>)>(
 "SELECT j.id,p.shop_id,p.id,j.payload->>'_cid' FROM jobs j JOIN payments p
 ON p.id=CASE WHEN pg_input_is_valid(j.payload->>'payment_id','bigint') THEN (j.payload->>'payment_id')::bigint END
 AND p.shop_id=j.shop_id
 WHERE j.id>$1 AND j.queue='payments' AND j.kind='fulfill'
 AND j.run_at<=now() AND (j.status='queued' OR (j.status='running' AND j.lease_until<now()))
 AND p.status='paid' AND p.purpose='topup' AND p.order_id IS NULL AND p.fulfilled_at IS NULL
 AND (p.lease_until IS NULL OR p.lease_until<now())
 ORDER BY j.id LIMIT 1 FOR UPDATE OF j,p SKIP LOCKED")
 .bind(batch.next).fetch_optional(&mut *tx).await?;
        let Some((job, shop, payment, cid)) = next else {
            batch.next = 0;
            tx.rollback().await?;
            break;
        };
        batch.next = job;
        match apply(&mut tx, shop, payment, cid.as_deref()).await {
            Ok(Outcome::Credited { .. }) => {
                sqlx::query("UPDATE jobs SET status='done',attempts=attempts+1,finished_at=now(),updated_at=now(),claim_token=NULL,lease_until=NULL,last_error=NULL WHERE id=$1")
 .bind(job).execute(&mut *tx).await?;
                tx.commit().await?;
                batch.credited += 1;
            }
            Ok(Outcome::NeedsBilling | Outcome::Skipped) => {
                tx.rollback().await?;
                batch.deferred += 1;
            }
            Err(Error::Database(e)) => return Err(Error::Database(e)),
            Err(_) => {
                tx.rollback().await?;
                batch.failed += 1;
            }
        }
    }
    Ok(batch)
}

pub async fn close_month(
    tx: &mut sqlx::PgConnection,
    profile: i64,
    days: i32,
) -> Result<(), Error> {
    sqlx::query(
        "WITH period AS (SELECT date_trunc('month',now(),'UTC') AS cutoff),
          statement_amount AS (
            SELECT r.id,c.cutoff,greatest(0,r.billing_debt-coalesce((SELECT sum(m.remaining)
              FROM credit_months m WHERE m.profile_id=r.id AND m.cutoff<c.cutoff),0)) AS amount
            FROM reseller_profiles r CROSS JOIN period c WHERE r.id=$1 AND r.created_at<c.cutoff
              AND (r.last_billed_at IS NULL OR r.last_billed_at<c.cutoff))
          INSERT INTO credit_months(profile_id,cutoff,due,amount,remaining,noticed)
          SELECT id,cutoff,cutoff+make_interval(days=>$2),amount,amount,-1 FROM statement_amount
          ON CONFLICT(profile_id,cutoff) DO NOTHING",
    )
    .bind(profile)
    .bind(days)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

pub struct Collection<'a> {
    pub shop: i64,
    pub profile: i64,
    pub charged: i64,
    pub after: i64,
    pub limit: i64,
    pub monthly: bool,
    pub cid: Option<&'a str>,
}
pub async fn allocate(
    tx: &mut sqlx::PgConnection,
    collection: Collection<'_>,
) -> Result<bool, Error> {
    let Collection {
        shop,
        profile,
        charged,
        after,
        limit,
        monthly,
        cid,
    } = collection;
    let rows = sqlx::query_as::<_, (i64, i64, i32, i32)>(
        "SELECT id,remaining,noticed,CASE WHEN now()<due THEN 0
            WHEN now()-due>=interval '14 days' THEN 4 WHEN now()-due>=interval '7 days' THEN 3
            WHEN now()-due>=interval '3 days' THEN 2 ELSE 1 END
            FROM credit_months WHERE profile_id=$1 AND remaining>0 ORDER BY cutoff FOR UPDATE",
    )
    .bind(profile)
    .fetch_all(&mut *tx)
    .await?;
    let mut left = charged;
    let mut outstanding = 0;
    let mut level = 0;
    for (id, remaining, noticed, step) in rows {
        let paid = remaining.min(left);
        left -= paid;
        let rest = remaining - paid;
        if rest > after - outstanding {
            return Err(Error::ReplayConflict);
        }
        outstanding += rest;
        let mut next = noticed;
        if monthly && rest > 0 {
            level = level.max(step);
            if step > noticed {
                let notice =
                    json!({"profile_id":profile,"notice":"credit","statement":id,"level":step});
                let key = format!("credit:{id}:{step}");
                queue::enqueue(
                    tx,
                    queue::Job {
                        shop: Some(shop),
                        queue: "notify",
                        kind: "reseller_notice",
                        payload: &notice,
                        dedupe: Some(&key),
                        maximum: 8,
                        delay_seconds: 0.,
                    },
                    cid,
                )
                .await?;
                next = step;
            }
        }
        if paid > 0 || next != noticed {
            sqlx::query("UPDATE credit_months SET remaining=$2,noticed=$3 WHERE id=$1")
                .bind(id)
                .bind(rest)
                .bind(next)
                .execute(&mut *tx)
                .await?;
        }
    }
    Ok(after > limit.max(0) || level == 4 || (level > 0 && after > outstanding))
}
