//! PostgreSQL adapter for the shared ledger rules. The caller owns the outer transaction.
use pauru_core::ledger::{self, Account, Line};
use sqlx::{Acquire, PgPool, Postgres, Transaction};
use std::collections::BTreeMap;

#[derive(Debug)]
pub enum Error {
    Database(sqlx::Error),
    Rule(ledger::Error),
    ReplayConflict,
    MissingJournal,
    InvalidAmount,
    InvalidAccount,
}
impl From<sqlx::Error> for Error {
    fn from(e: sqlx::Error) -> Self {
        Self::Database(e)
    }
}
impl From<ledger::Error> for Error {
    fn from(e: ledger::Error) -> Self {
        Self::Rule(e)
    }
}

#[derive(Default, Clone)]
pub struct Journal<'a> {
    pub shop: i64,
    pub kind: &'a str,
    pub key: &'a str,
    pub reference_type: Option<&'a str>,
    pub reference_id: Option<i64>,
    pub memo: Option<&'a str>,
    pub actor: Option<&'a str>,
    pub reverses: Option<i64>,
}
#[derive(Debug, PartialEq)]
pub struct Posted {
    pub id: i64,
    pub created: bool,
}

pub async fn post(
    tx: &mut Transaction<'_, Postgres>,
    j: Journal<'_>,
    lines: &[Line],
) -> Result<Posted, Error> {
    let merged = ledger::merge(lines)?;
    let mut save = tx.begin().await?;
    let inserted=sqlx::query_scalar::<_,i64>(
 "INSERT INTO ledger_journals(shop_id,kind,idempotency_key,reference_type,reference_id,memo,actor,reverses_id,created_at)
 VALUES($1,$2,$3,$4,$5,$6,$7,$8,now()) ON CONFLICT(idempotency_key) DO NOTHING RETURNING id")
 .bind(j.shop).bind(j.kind).bind(j.key).bind(j.reference_type).bind(j.reference_id).bind(j.memo).bind(j.actor).bind(j.reverses)
 .fetch_optional(&mut *save).await?;
    let Some(id) = inserted else {
        let id=sqlx::query_scalar::<_,i64>("SELECT id FROM ledger_journals WHERE idempotency_key=$1 AND shop_id=$2 AND kind=$3
 AND reference_type IS NOT DISTINCT FROM $4 AND reference_id IS NOT DISTINCT FROM $5 AND reverses_id IS NOT DISTINCT FROM $6")
 .bind(j.key).bind(j.shop).bind(j.kind).bind(j.reference_type).bind(j.reference_id).bind(j.reverses)
 .fetch_optional(&mut *save).await?.ok_or(Error::ReplayConflict)?;
        let old = sqlx::query_as::<_, Line>(
            "SELECT account_id,amount FROM ledger_entries WHERE journal_id=$1",
        )
        .bind(id)
        .fetch_all(&mut *save)
        .await?;
        let map = |v: Vec<Line>| v.into_iter().collect::<BTreeMap<_, _>>();
        if map(ledger::merge(&old)?) != map(merged) {
            return Err(Error::ReplayConflict);
        }
        save.commit().await?;
        return Ok(Posted { id, created: false });
    };
    let ids: Vec<_> = merged.iter().map(|x| x.0).collect();
    let accounts=sqlx::query_as::<_,Account>("SELECT id,shop_id,balance,allow_negative FROM ledger_accounts WHERE id=ANY($1) ORDER BY id FOR UPDATE")
 .bind(&ids).fetch_all(&mut *save).await?;
    let balances: BTreeMap<_, _> = ledger::project(j.shop, &merged, &accounts)?
        .into_iter()
        .collect();
    let amounts: BTreeMap<_, _> = merged.into_iter().collect();
    for (account, balance) in balances {
        let changed =
            sqlx::query("UPDATE ledger_accounts SET balance=$1 WHERE id=$2 AND shop_id=$3")
                .bind(balance)
                .bind(account)
                .bind(j.shop)
                .execute(&mut *save)
                .await?;
        if changed.rows_affected() != 1 {
            return Err(ledger::Error::Unknown.into());
        }
        sqlx::query("INSERT INTO ledger_entries(journal_id,account_id,amount,balance_after,created_at) VALUES($1,$2,$3,$4,now())")
 .bind(id).bind(account).bind(amounts[&account]).bind(balance).execute(&mut *save).await?;
    }
    save.commit().await?;
    Ok(Posted { id, created: true })
}

pub async fn reverse(
    tx: &mut Transaction<'_, Postgres>,
    id: i64,
    key: &str,
    actor: Option<&str>,
    memo: Option<&str>,
) -> Result<Posted, Error> {
    let (shop, kind, ref_type, ref_id) =
        sqlx::query_as::<_, (i64, String, Option<String>, Option<i64>)>(
            "SELECT shop_id,kind,reference_type,reference_id FROM ledger_journals WHERE id=$1",
        )
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(Error::MissingJournal)?;
    let mut entries = sqlx::query_as::<_, Line>(
        "SELECT account_id,amount FROM ledger_entries WHERE journal_id=$1 ORDER BY id",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    for (_, value) in &mut entries {
        *value = value.checked_neg().ok_or(ledger::Error::Overflow)?
    }
    let kind: String = format!("reversal:{kind}").chars().take(32).collect();
    let default = format!("reverses journal {id}");
    post(
        tx,
        Journal {
            shop,
            kind: &kind,
            key,
            reference_type: ref_type.as_deref(),
            reference_id: ref_id,
            actor,
            memo: Some(memo.filter(|s| !s.is_empty()).unwrap_or(&default)),
            reverses: Some(id),
        },
        &entries,
    )
    .await
}

/// One statement gives both checks the same snapshot. Return only discrepancies.
/// NUMERIC sums are decoded as text to avoid narrowing a corrupt journal to BIGINT.
pub async fn reconcile(db: &PgPool) -> Result<Vec<(String, String, String)>, sqlx::Error> {
    let mut conn = db.acquire().await?;
    reconcile_connection(&mut conn).await
}

pub async fn reconcile_connection(
    db: &mut sqlx::PgConnection,
) -> Result<Vec<(String, String, String)>, sqlx::Error> {
    sqlx::query_as("SELECT a.code::text,a.balance::text,coalesce(sum(e.amount),0)::text
 FROM ledger_accounts a LEFT JOIN ledger_entries e ON a.id=e.account_id
 GROUP BY a.id,a.code,a.balance HAVING a.balance<>coalesce(sum(e.amount),0)
 UNION ALL SELECT 'journal:'||journal_id,'0','0' FROM ledger_entries GROUP BY journal_id HAVING sum(amount)<>0 ORDER BY 1")
 .fetch_all(db).await
}
