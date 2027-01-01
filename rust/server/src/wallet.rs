//! Shop-scoped wallet operations. No payment provider calls or independent commits.
use crate::ledger::{Error, Journal, Posted, post, reverse};
use sqlx::{Acquire, PgConnection, Postgres, Transaction};

pub enum Operation<'a> {
    Topup {
        provider: &'a str,
        payment: i64,
    },
    Charge(i64),
    Refund {
        order: i64,
        actor: Option<&'a str>,
    },
    Reward {
        key: &'a str,
        separate: bool,
        memo: Option<&'a str>,
    },
    Commission {
        key: &'a str,
        memo: Option<&'a str>,
    },
    Usage(&'a str),
    Adjustment {
        key: &'a str,
        actor: &'a str,
        memo: Option<&'a str>,
    },
}

async fn ensure(
    db: &mut PgConnection,
    shop: i64,
    code: &str,
    kind: &str,
    customer: Option<i64>,
) -> Result<i64, Error> {
    let lookup = "SELECT id,kind,customer_id,allow_negative FROM ledger_accounts WHERE shop_id=$1 AND code=$2";
    let negative = !matches!(kind, "wallet" | "referral");
    for attempt in 0..2 {
        if let Some((id, k, c, n)) = sqlx::query_as::<_, (i64, String, Option<i64>, bool)>(lookup)
            .bind(shop)
            .bind(code)
            .fetch_optional(&mut *db)
            .await?
        {
            return if k == kind && c == customer && n == negative {
                Ok(id)
            } else {
                Err(Error::InvalidAccount)
            };
        }
        if attempt == 0 {
            sqlx::query("INSERT INTO ledger_accounts(shop_id,code,kind,customer_id,balance,allow_negative,created_at)
 VALUES($1,$2,$3,$4,0,$5,now()) ON CONFLICT DO NOTHING").bind(shop).bind(code).bind(kind).bind(customer).bind(negative).execute(&mut *db).await?;
        }
    }
    Err(Error::InvalidAccount)
}

pub async fn apply(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    customer: i64,
    amount: i64,
    op: Operation<'_>,
) -> Result<Option<Posted>, Error> {
    use Operation::*;
    if amount <= 0 && matches!(op, Charge(_) | Refund { .. } | Usage(_)) {
        return Ok(None);
    }
    if amount == 0 || amount == i64::MIN || (amount < 0 && !matches!(op, Adjustment { .. })) {
        return Err(Error::InvalidAmount);
    }
    let mut save = tx.begin().await?;
    if !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM customers WHERE id=$1 AND shop_id=$2)",
    )
    .bind(customer)
    .bind(shop)
    .fetch_one(&mut *save)
    .await?
    {
        return Err(Error::InvalidAccount);
    }
    let wallet = if matches!(op, Reward { separate: true, .. }) {
        ensure(
            &mut save,
            shop,
            &format!("invites:{customer}"),
            "referral",
            None,
        )
        .await?
    } else {
        ensure(
            &mut save,
            shop,
            &format!("wallet:{customer}"),
            "wallet",
            Some(customer),
        )
        .await?
    };
    let mut j = Journal {
        shop,
        ..Default::default()
    };
    let key;
    let gateway;
    let (system, kind, credit) = match op {
        Topup { provider, payment } => {
            gateway = format!("gateway:{provider}");
            key = format!("payment:{payment}:credit");
            j.kind = "topup";
            j.key = &key;
            j.reference_type = Some("payment");
            j.reference_id = Some(payment);
            (gateway.as_str(), "gateway", true)
        }
        Charge(order) | Refund { order, .. } => {
            let refund = matches!(op, Refund { .. });
            if let Refund { actor, .. } = op {
                j.actor = actor;
            }
            j.kind = if refund { "refund" } else { "charge" };
            key = format!("order:{order}:{}", j.kind);
            j.key = &key;
            j.reference_type = Some("order");
            j.reference_id = Some(order);
            ("revenue", "revenue", refund)
        }
        Reward { key, memo, .. } => {
            j.kind = "reward";
            j.key = key;
            j.memo = memo;
            ("promotions", "promotions", true)
        }
        Commission { key, memo } => {
            j.kind = "commission";
            j.key = key;
            j.memo = memo;
            ("commissions", "commissions", true)
        }
        Usage(key) => {
            j.kind = "usage";
            j.key = key;
            ("revenue", "revenue", false)
        }
        Adjustment { key, memo, actor } => {
            j.kind = "adjustment";
            j.key = key;
            j.memo = memo;
            j.actor = Some(actor);
            ("adjustments", "adjustments", amount > 0)
        }
    };
    let other = ensure(&mut save, shop, system, kind, None).await?;
    let delta = if credit { amount } else { -amount.abs() };
    let posted = post(&mut save, j, &[(other, -delta), (wallet, delta)]).await?;
    if let Refund { order, actor } = op {
        let key = format!("order:{order}:cashback");
        if let Some(id) = sqlx::query_scalar::<_, i64>(
            "SELECT id FROM ledger_journals WHERE shop_id=$1 AND idempotency_key=$2",
        )
        .bind(shop)
        .bind(&key)
        .fetch_optional(&mut *save)
        .await?
        {
            reverse(&mut save, id, &format!("{key}:reverse"), actor, None).await?;
        }
    }
    save.commit().await?;
    Ok(Some(posted))
}

pub async fn balance(db: &mut PgConnection, shop: i64, customer: i64) -> Result<i64, Error> {
    Ok(sqlx::query_scalar(
        "SELECT balance FROM ledger_accounts WHERE shop_id=$1 AND customer_id=$2 AND kind='wallet'",
    )
    .bind(shop)
    .bind(customer)
    .fetch_optional(db)
    .await?
    .unwrap_or(0))
}
pub struct Entry {
    pub id: i64,
    pub journal: i64,
    pub amount: i64,
    pub balance: i64,
    pub kind: String,
    pub memo: Option<String>,
}
pub async fn history(
    db: &mut PgConnection,
    shop: i64,
    customer: i64,
    before: Option<i64>,
    limit: i64,
) -> Result<Vec<Entry>, Error> {
    let rows=sqlx::query_as::<_,(i64,i64,i64,i64,String,Option<String>)>("SELECT e.id,j.id,e.amount,e.balance_after,j.kind,j.memo
 FROM ledger_accounts a JOIN ledger_entries e ON e.account_id=a.id JOIN ledger_journals j ON j.id=e.journal_id AND j.shop_id=a.shop_id
 WHERE a.shop_id=$1 AND a.customer_id=$2 AND ($3::bigint IS NULL OR e.id<$3) ORDER BY e.id DESC LIMIT $4")
 .bind(shop).bind(customer).bind(before).bind(limit).fetch_all(db).await?;
    Ok(rows
        .into_iter()
        .map(|(id, journal, amount, balance, kind, memo)| Entry {
            id,
            journal,
            amount,
            balance,
            kind,
            memo,
        })
        .collect())
}

/// Resolve a wallet for a customer already checked against the current shop.
pub async fn ensure_customer(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    customer: i64,
) -> Result<i64, Error> {
    if !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT FROM customers WHERE shop_id=$1 AND id=$2)",
    )
    .bind(shop)
    .bind(customer)
    .fetch_one(&mut **tx)
    .await?
    {
        return Err(Error::InvalidAccount);
    }
    ensure(
        tx,
        shop,
        &format!("wallet:{customer}"),
        "wallet",
        Some(customer),
    )
    .await
}

/// Transfer a gateway collection into the bank using the same account checks as top-ups.
pub async fn record_settlement(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    provider: &str,
    amount: i64,
    staff: i64,
    memo: &str,
) -> Result<i64, Error> {
    if amount <= 0 {
        return Err(Error::InvalidAmount);
    }
    let bank = ensure(tx, shop, "bank", "bank", None).await?;
    let gateway = ensure(tx, shop, &format!("gateway:{provider}"), "gateway", None).await?;
    let nonce: String = sqlx::query_scalar("SELECT replace(gen_random_uuid()::text,'-','')")
        .fetch_one(&mut **tx)
        .await?;
    let key = format!("settlement:{shop}:{nonce}");
    let actor = format!("staff:{staff}");
    let posted = post(
        tx,
        Journal {
            shop,
            kind: "settlement",
            key: &key,
            actor: Some(&actor),
            memo: Some(memo),
            ..Default::default()
        },
        &[(bank, -amount), (gateway, amount)],
    )
    .await?;
    Ok(posted.id)
}
