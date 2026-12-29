//! Reports use local calendar boundaries and exclude test buyers.
//! SQL performs aggregation before returning data to the HTTP process.
use super::*;
use axum::{http::header, response::IntoResponse};

const PERIOD: &str = "WITH period AS (SELECT $2::text::date::timestamp AT TIME ZONE $4 AS lo,
 ($3::text::date+1)::timestamp AT TIME ZONE $4 AS hi),
 scope AS (
 SELECT r.customer_id FROM reseller_profiles r WHERE r.shop_id=$1 AND (r.id=$5::bigint OR r.parent_id=$5)
 )";

fn bounded(r: Request<'_>, key: &'static str, default: i64, lo: i64, hi: i64) -> Result<i64> {
    let n = r.number(key, default)?;
    if (lo..=hi).contains(&n) {
        Ok(n)
    } else {
        Err(Failure::Invalid(vec![key]))
    }
}

async fn dates(c: &mut Context<'_>, r: Request<'_>, zone: &str) -> Result<(String, String)> {
    for field in ["start", "end"] {
        if let Some(v) = r.query.get(field)
            && (v.len() != 10
                || !v.bytes().enumerate().all(|(i, ch)| {
                    if matches!(i, 4 | 7) {
                        ch == b'-'
                    } else {
                        ch.is_ascii_digit()
                    }
                }))
        {
            return Err(Failure::Invalid(vec![field]));
        }
    }
    let (start,end,span):(Option<String>,Option<String>,Option<i32>)=sqlx::query_as(
 "WITH last_day AS (SELECT CASE WHEN $2::text IS NULL THEN (now() AT TIME ZONE $3)::date WHEN pg_input_is_valid($2,'date') THEN $2::text::date END AS finish),
 bounds AS (SELECT CASE WHEN $1::text IS NULL THEN finish-29 WHEN pg_input_is_valid($1,'date') THEN $1::text::date END AS begin_date,finish FROM last_day)
 SELECT begin_date::text,finish::text,finish-begin_date FROM bounds")
 .bind(r.query.get("start")).bind(r.query.get("end")).bind(zone).fetch_one(&mut *c.db).await?;
    let last = end.ok_or(Failure::Invalid(vec!["end"]))?;
    let first = start.ok_or(Failure::Invalid(vec!["start"]))?;
    match span {
        Some(..=-1) => Err(Failure::Rule("bad_range")),
        Some(367..) => Err(Failure::Rule("range_too_long")),
        _ => Ok((first, last)),
    }
}

pub(super) async fn execute(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    if r.op == ReferralRank {
        let days = bounded(r, "days", 0, 0, 365)? as i32;
        let limit = bounded(r, "limit", 50, 1, 200)?;
        return Ok(sqlx::query_scalar(include_str!("analytics/referrals.sql"))
            .bind(c.shop)
            .bind(days)
            .bind(limit)
            .fetch_one(&mut *c.db)
            .await?);
    }
    let zone = std::env::var("TIMEZONE").unwrap_or_else(|_| "Asia/Tehran".to_owned());
    let (first, last) = dates(c, r, &zone).await?;
    let body = match r.op {
        Sales | SalesCsv => include_str!("analytics/sales.sql"),
        TopCustomers => include_str!("analytics/top.sql"),
        Funnel => include_str!("analytics/funnel.sql"),
        _ => unreachable!(),
    };
    let sql = format!("{PERIOD}{body}");
    let mut q = sqlx::query_scalar(&sql)
        .bind(c.shop)
        .bind(&first)
        .bind(&last)
        .bind(zone)
        .bind(r.report_profile);
    if r.op == TopCustomers {
        q = q.bind(bounded(r, "limit", 20, 1, 100)?)
    }
    let mut out: Value = q.fetch_one(&mut *c.db).await?;
    out["start"] = json!(first);
    out["end"] = json!(last);
    if matches!(r.op, Sales | SalesCsv) {
        if r.report_profile.is_some()
            && let Some(map) = out.as_object_mut()
        {
            map.remove("providers");
        }
        let current = out["totals"]["amount"].as_f64().unwrap_or_default();
        let previous = out["previous"]["amount"].as_f64().unwrap_or_default();
        out["previous"]["change_percent"] = json!(
            (previous > 0.)
                .then(|| ((current - previous) * 100. / previous).round_ties_even() as i64)
        );
    }
    if let Some(n) = out["days_to_first"].as_f64() {
        out["days_to_first"] = json!((n * 10.).round_ties_even() / 10.);
    }
    Ok(timestamps::normalize(out))
}

pub(crate) fn download(data: Value) -> Response {
    let mut csv = String::from("\u{feff}");
    for (key, fields) in [
        ("days", "day,orders,amount"),
        ("plans", "plan,kind,orders,amount"),
        ("providers", "provider,payments,amount"),
    ] {
        if data.get(key).is_none() {
            continue;
        }
        if key != "days" {
            csv.push_str("\r\n")
        }
        csv.push_str(fields);
        csv.push_str("\r\n");
        for row in data[key].as_array().into_iter().flatten() {
            for (i, column) in fields.split(',').enumerate() {
                if i > 0 {
                    csv.push(',')
                }
                if column == "plan" && row[column].as_str().is_none_or(str::is_empty) {
                    csv.push_str("'-")
                } else {
                    crate::admin::csv_field(&mut csv, &row[column]);
                }
            }
            csv.push_str("\r\n");
        }
    }
    let name = format!(
        "attachment; filename=\"sales-{}-{}.csv\"",
        data["start"].as_str().unwrap_or_default(),
        data["end"].as_str().unwrap_or_default()
    );
    (
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (header::CONTENT_DISPOSITION, name),
            (header::CACHE_CONTROL, "no-store".to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        csv,
    )
        .into_response()
}
