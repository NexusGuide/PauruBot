//! Atomic PostgreSQL upgrade for the single-role development deployment.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use sqlx::{PgConnection, PgPool};
use std::{collections::HashSet, error::Error};
type Result<T> = std::result::Result<T, Box<dyn Error>>;
#[derive(Deserialize)]
struct Step {
    id: String,
    parents: Vec<String>,
    sql: String,
}

fn ancestors(plan: &[Step], heads: &[String]) -> Result<HashSet<String>> {
    let mut needed: HashSet<_> = heads.iter().cloned().collect();
    let mut found = HashSet::new();
    for step in plan.iter().rev() {
        if needed.remove(&step.id) {
            found.insert(step.id.clone());
            needed.extend(step.parents.iter().cloned());
        }
    }
    if !needed.is_empty() {
        return Err("unknown revision or incomplete upgrade graph".into());
    }
    Ok(found)
}

async fn backfill(db: &mut PgConnection) -> Result<()> {
    loop {
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM services WHERE sub_token IS NULL ORDER BY id LIMIT 1000",
        )
        .fetch_all(&mut *db)
        .await?;
        if ids.is_empty() {
            return Ok(());
        }
        let mut tokens = Vec::with_capacity(ids.len());
        for _ in &ids {
            let mut raw = [0u8; 24];
            getrandom::getrandom(&mut raw).map_err(|_| "entropy unavailable")?;
            tokens.push(URL_SAFE_NO_PAD.encode(raw));
        }
        sqlx::query("UPDATE services s SET sub_token=v.token FROM unnest($1::bigint[],$2::text[]) v(id,token) WHERE s.id=v.id AND s.sub_token IS NULL").bind(ids).bind(tokens).execute(&mut *db).await?;
    }
}

pub(super) async fn run(pool: &PgPool) -> Result<()> {
    if std::env::var_os("DATABASE_OWNER_URL").is_some_and(|s| !s.is_empty()) {
        return Err(
            "split owner/runtime grants are not supported by this development command".into(),
        );
    }
    let plan: Vec<Step> = serde_json::from_str(include_str!("migrations.json"))?;
    let all = ancestors(&plan, &[super::HEAD.to_owned()])?;
    if all.len() != plan.len() {
        return Err("upgrade graph is disconnected".into());
    }
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION READ WRITE")
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "SELECT pg_advisory_xact_lock(hashtext('pauru-schema'),hashtext(current_schema()))",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query("CREATE TABLE IF NOT EXISTS alembic_version(version_num varchar(32) NOT NULL CONSTRAINT alembic_version_pkc PRIMARY KEY)").execute(&mut *tx).await?;
    sqlx::query("LOCK TABLE alembic_version IN EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    let heads: Vec<String> = sqlx::query_scalar("SELECT version_num FROM alembic_version")
        .fetch_all(&mut *tx)
        .await?;
    let done = ancestors(&plan, &heads)?;
    for step in plan.iter().filter(|s| !done.contains(&s.id)) {
        if !step.sql.is_empty() {
            sqlx::raw_sql(&step.sql).execute(&mut *tx).await?;
        }
        if step.id == "0004" {
            backfill(&mut tx).await?;
        }
    }
    if heads != [super::HEAD] {
        sqlx::query("DELETE FROM alembic_version")
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO alembic_version(version_num) VALUES($1)")
            .bind(super::HEAD)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    println!(
        "{}",
        serde_json::json!({"head":super::HEAD,"applied":plan.len()-done.len()})
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolves_merged_heads_and_rejects_unknown_revisions() {
        let plan: Vec<Step> = serde_json::from_str(include_str!("migrations.json")).unwrap();
        let merge = plan.iter().find(|s| s.id == "0061_release062").unwrap();
        assert_eq!(
            ancestors(&plan, &merge.parents).unwrap().len() + 2,
            plan.len()
        );
        assert!(ancestors(&plan, &["future".into()]).is_err());
    }
}
