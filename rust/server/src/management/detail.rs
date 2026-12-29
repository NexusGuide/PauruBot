//! Assemble the customer file using the same commerce, service and account fields as the list views.
use super::*;
use crate::{commerce, tickets::LABEL};
pub(super) async fn detail(c: &mut Context<'_>, id: i64, review: bool) -> Result<Value> {
    let sql = include_str!("detail.sql")
        .replace("{customer_fields}", include_str!("../customer_fields.sql"))
        .replace("{service_fields}", include_str!("../service_fields.sql"))
        .replace("{customer_label}", LABEL);
    let base = std::env::var("PUBLIC_URL").unwrap_or_default();
    let mut out: Value = sqlx::query_scalar(&sql)
        .bind(c.shop)
        .bind(id)
        .bind(base.trim_end_matches('/'))
        .bind(review)
        .fetch_optional(&mut *c.db)
        .await?
        .ok_or(Failure::NotFound)?;
    for key in ["customer", "trial", "reseller"] {
        if let Some(value) = out.get_mut(key) {
            timestamps::row(value)
        }
    }
    let sql = include_str!("../panel_accounts.sql").replace("{customer}", LABEL);
    out["panel_accounts"] = sqlx::query_scalar(&sql)
        .bind(c.shop)
        .bind(id)
        .bind(None::<String>)
        .bind(None::<String>)
        .bind(None::<i64>)
        .bind(None::<i64>)
        .bind(0_i64)
        .bind(None::<i64>)
        .fetch_one(&mut *c.db)
        .await?;
    for key in [
        "panel_accounts",
        "services",
        "payments",
        "tickets",
        "ledger",
    ] {
        if let Some(rows) = out[key].as_array_mut() {
            rows.iter_mut().for_each(timestamps::row)
        }
    }
    for (field, accounts) in [("orders", false), ("account_orders", true)] {
        let mut page = commerce::customer_orders(c.db, c.shop, id, accounts).await?;
        out[format!("{field}_total")] = page["total"].take();
        out[field] = page["items"].take();
    }
    Ok(out)
}
