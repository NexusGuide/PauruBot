//! Reseller billing history. Self-service routes never accept a profile selector.
use super::*;
use axum::{http::header, response::IntoResponse};

pub(super) async fn execute(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    if r.op == ResellerDirectory {
        let sql = include_str!("resellers.sql").replace("{label}", crate::tickets::LABEL);
        let mut result: Value = sqlx::query_scalar(&sql)
            .bind(c.shop)
            .fetch_one(&mut *c.db)
            .await?;
        for key in ["profiles", "applications"] {
            for row in result[key].as_array_mut().ok_or(Failure::Unavailable)? {
                timestamps::row(row);
            }
        }
        let mut permissions = pauru_core::access::grants("reseller", None);
        permissions.sort_unstable();
        result["permissions"] = json!(permissions);
        return Ok(result);
    }
    let own = matches!(r.op, OwnBilling | OwnBillingCsv | OwnHub | SubResellers);
    let id = if own { r.report_profile } else { r.id }.ok_or(Failure::NotFound)?;
    if r.op == SubResellers {
        let sql = include_str!("sub_resellers.sql").replace("{label}", crate::tickets::LABEL);
        let value = sqlx::query_scalar(&sql)
            .bind(c.shop)
            .bind(id)
            .fetch_optional(&mut *c.db)
            .await?
            .ok_or(Failure::NotFound)?;
        return Ok(timestamps::normalize(value));
    }
    if matches!(r.op, Hub | OwnHub) {
        let (balance, debt, spent, mut timeline) =
            sqlx::query_as::<_, (i64, i64, i64, Value)>(include_str!("hub.sql"))
                .bind(c.shop)
                .bind(id)
                .bind(own)
                .fetch_optional(&mut *c.db)
                .await?
                .ok_or(Failure::NotFound)?;
        let (daily, days) = pauru_core::operations::runway(balance, debt, spent, 7);
        for item in timeline.as_array_mut().ok_or(Failure::Unavailable)? {
            timestamps::row(item);
        }
        return Ok(
            json!({"timeline":timeline,"runway":{"balance":balance,"debt":debt,"daily_spend":daily,
            "days":days,"hours":days.map(|d|(d*24.) as i64),"low":days.is_some_and(|d|d<2.),"window_days":7}}),
        );
    }
    let mut body:Value=sqlx::query_scalar("SELECT json_build_object(
        'billing_mode',p.billing_mode,'debt',p.billing_debt,'credit_limit',p.credit_limit,
        'suspended_at',p.suspended_at,'items',coalesce((
            SELECT json_agg(x ORDER BY x.id DESC) FROM (
                SELECT id,period_start,period_end,used_bytes,service_hours,active_services,amount,charged,debt_after
                FROM reseller_billing_snapshots WHERE shop_id=p.shop_id AND profile_id=p.id
                ORDER BY id DESC LIMIT $3
            ) x),'[]'::json))
        FROM reseller_profiles p WHERE p.id=$1 AND p.shop_id=$2
        AND (NOT $4 OR (p.is_active AND (p.expires_at IS NULL OR p.expires_at>now())))
        AND (NOT $5 OR p.parent_id IS NULL)")
        .bind(id).bind(c.shop).bind(if r.csv(){500i64}else{100}).bind(own).bind(r.op==OwnBillingCsv)
        .fetch_optional(&mut *c.db).await?.ok_or(Failure::NotFound)?;
    timestamps::row(&mut body);
    if r.csv() {
        body["profile_id"] = json!(id);
    }
    Ok(timestamps::normalize(body))
}

pub(super) fn download(body: Value) -> Response {
    let id = body["profile_id"].as_i64().unwrap_or_default();
    let mut csv = String::from(
        "\u{feff}id,period_start,period_end,used_bytes,service_hours,active_services,amount,charged,debt_after\r\n",
    );
    for row in body["items"].as_array().into_iter().flatten() {
        use std::fmt::Write;
        let n = |key: &str| row[key].as_i64().unwrap_or_default();
        let _ = write!(
            csv,
            "{},{},{},{},{},{},{},{},{}\r\n",
            n("id"),
            row["period_start"].as_str().unwrap_or_default(),
            row["period_end"].as_str().unwrap_or_default(),
            n("used_bytes"),
            n("service_hours"),
            n("active_services"),
            n("amount"),
            n("charged"),
            n("debt_after")
        );
    }
    (
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"reseller-{id}-billing.csv\""),
            ),
        ],
        csv,
    )
        .into_response()
}
