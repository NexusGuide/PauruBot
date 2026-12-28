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
    let Some((customer, provider, amount)) = sqlx::query_as::<_, (i64, String, i64)>(
        "SELECT customer_id,provider,amount FROM payments
         WHERE id=$1 AND shop_id=$2 AND purpose='topup' AND order_id IS NULL AND status='paid'
           AND fulfilled_at IS NULL AND (lease_until IS NULL OR lease_until<now())
         FOR UPDATE SKIP LOCKED",
    )
    .bind(id)
    .bind(shop)
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(Outcome::Skipped);
    };
    let config: Value = sqlx::query_scalar(
        "SELECT coalesce(jsonb_object_agg(key,value),'{}'::jsonb) FROM shop_settings
        WHERE shop_id=$1 AND key IN ('credit_monthly','topup_bonus_rules','rebate_topup_percent')",
    )
    .bind(shop)
    .fetch_one(&mut *tx)
    .await?;
    let profile = sqlx::query(
        "SELECT is_active AND (expires_at IS NULL OR expires_at>now()) AS active,
        billing_debt>0 AND credit_limit>0 AND billing_mode IN ('usage','hourly') AS has_debt
        FROM reseller_profiles WHERE shop_id=$1 AND customer_id=$2 FOR UPDATE",
    )
    .bind(shop)
    .bind(customer)
    .fetch_optional(&mut *tx)
    .await?;
    let reseller = if let Some(row) = profile {
        if config["credit_monthly"] == true && row.try_get::<bool, _>("has_debt")? {
            return Ok(Outcome::NeedsBilling);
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
        &mut tx,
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
                &mut tx,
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
    if queue::enqueue(&mut tx, job, None).await?.is_none() {
        return Err(Error::ReplayConflict);
    }
    let result=sqlx::query("UPDATE payments SET fulfilled_at=now(),updated_at=now(),claim_token=NULL,
        lease_until=NULL,attempts=attempts+1 WHERE id=$1 AND shop_id=$2 AND status='paid' AND fulfilled_at IS NULL")
        .bind(id).bind(shop).execute(&mut *tx).await?;
    if result.rows_affected() != 1 {
        return Err(Error::ReplayConflict);
    }
    tx.commit().await?;
    Ok(Outcome::Credited {
        amount,
        bonus,
        cashback,
    })
}
