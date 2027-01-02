//! Typed administrative discount and gift-code writes. Usage counters are never caller supplied.
use super::*;
use pauru_server::queue;
use serde::{Deserialize, Serialize};
#[derive(Serialize, Deserialize)]
struct Common {
    code: String,
    max_uses: Option<i32>,
    expires_at: Option<String>,
    note: Option<String>,
    #[serde(default = "yes")]
    is_active: bool,
}
fn yes() -> bool {
    true
}
fn one() -> i32 {
    1
}
fn percent() -> String {
    "percent".into()
}
#[derive(Serialize, Deserialize)]
struct Gift {
    amount: i64,
    #[serde(default)]
    new_customers_only: bool,
}
#[derive(Serialize, Deserialize)]
struct Discount {
    #[serde(default = "percent")]
    kind: String,
    value: i64,
    max_discount: Option<i64>,
    #[serde(default)]
    min_amount: i64,
    #[serde(default = "one")]
    per_customer_limit: i32,
    #[serde(default)]
    plan_ids: Vec<i64>,
    #[serde(default)]
    account_plan_ids: Vec<i64>,
    #[serde(default)]
    first_purchase_only: bool,
    #[serde(default)]
    sticky: bool,
    starts_at: Option<String>,
    #[serde(skip_serializing)]
    customer_telegram_id: Option<i64>,
}
fn invalid(key: &'static str) -> Failure {
    Failure::Invalid(vec![key])
}
async fn date(ctx: &mut Context<'_>, key: &'static str, raw: Option<&str>) -> Result<()> {
    let Some(s) = raw else { return Ok(()) };
    if s.len() < 10
        || s.len() > 48
        || !s
            .bytes()
            .all(|c| c.is_ascii_digit() || b"TtZz:. +-".contains(&c))
        || !sqlx::query_scalar::<_, bool>("SELECT pg_input_is_valid($1,'timestamptz')")
            .bind(s)
            .fetch_one(&mut *ctx.db)
            .await?
    {
        return Err(invalid(key));
    }
    Ok(())
}
async fn plans(
    ctx: &mut Context<'_>,
    ids: &mut Vec<i64>,
    table: &'static str,
    key: &'static str,
) -> Result<()> {
    ids.retain(|i| *i > 0);
    ids.sort_unstable();
    ids.dedup();
    if !ids.is_empty() {
        let sql = format!("SELECT count(*) FROM {table} WHERE shop_id=$1 AND id=ANY($2)");
        let n: i64 = sqlx::query_scalar(&sql)
            .bind(ctx.shop)
            .bind(&*ids)
            .fetch_one(&mut *ctx.db)
            .await?;
        if n as usize != ids.len() {
            return Err(Failure::Rule(key));
        }
    }
    Ok(())
}
pub(super) async fn save(ctx: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let gift = matches!(r.op, SaveGift | BulkGift);
    let mut body = r.body.clone();
    let batch = if matches!(r.op, BulkGift | BulkDiscount) {
        let count = body["count"]
            .as_u64()
            .filter(|n| (2..=100).contains(n))
            .ok_or_else(|| invalid("count"))?;
        let prefix = match body.get("prefix") {
            None => String::new(),
            Some(Value::String(s))
                if s.len() <= 12
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c)) =>
            {
                s.to_ascii_uppercase()
            }
            _ => return Err(invalid("prefix")),
        };
        // Private assignment is supported only by single-code creation.
        body["customer_telegram_id"] = Value::Null;
        if body.get("max_uses").is_none() {
            body["max_uses"] = json!(1)
        }
        body["code"] = json!("");
        Some((count as usize, prefix))
    } else {
        None
    };
    let (table, entity, extra) = if gift {
        ("gift_codes", "gift", "amount,new_customers_only")
    } else {
        (
            "discount_codes",
            "discount",
            "kind,value,max_discount,min_amount,per_customer_limit,plan_ids,account_plan_ids,first_purchase_only,sticky,starts_at,customer_id",
        )
    };
    let common: Common = serde_json::from_value(body.clone()).map_err(|_| invalid("code"))?;
    let code = &common.code;
    if batch.is_none()
        && (!(if gift { 4 } else { 2 }..=32).contains(&code.len())
            || !code
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c)))
    {
        return Err(invalid("code"));
    }
    if common
        .note
        .as_ref()
        .is_some_and(|s| s.chars().count() > 255 || s.contains('\0'))
    {
        return Err(invalid("note"));
    }
    if common.max_uses.is_some_and(|n| n < 1) {
        return Err(invalid("max_uses"));
    }
    date(ctx, "expires_at", common.expires_at.as_deref()).await?;
    // Serialize case-insensitive checks between native writers in this shop.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
        .bind(format!("codes:{table}:{}", ctx.shop))
        .execute(&mut *ctx.db)
        .await?;
    let mut prior = None;
    if let Some(id) = r.id {
        let sql =
            format!("SELECT to_jsonb(t) FROM {table} t WHERE shop_id=$1 AND id=$2 FOR UPDATE");
        let mut old: Value = sqlx::query_scalar(&sql)
            .bind(ctx.shop)
            .bind(id)
            .fetch_optional(&mut *ctx.db)
            .await?
            .ok_or(Failure::NotFound)?;
        timestamps::row(&mut old);
        prior = Some(old)
    }
    let exists = format!(
        "SELECT EXISTS(SELECT FROM {table} WHERE shop_id=$1 AND lower(code)=lower($2) AND id IS DISTINCT FROM $3)"
    );
    if batch.is_none()
        && sqlx::query_scalar::<_, bool>(&exists)
            .bind(ctx.shop)
            .bind(code)
            .bind(r.id)
            .fetch_one(&mut *ctx.db)
            .await?
    {
        return Err(Failure::Conflict("code_exists"));
    }
    let mut telegram = None;
    let mut values = if gift {
        let g: Gift = serde_json::from_value(body.clone()).map_err(|_| invalid("amount"))?;
        if !(if batch.is_some() { 1 } else { 1000 }..=10_000_000_000).contains(&g.amount) {
            return Err(invalid("amount"));
        }
        json!(g)
    } else {
        let mut d: Discount = serde_json::from_value(body.clone()).map_err(|_| invalid("value"))?;
        if !(1..=10_000_000_000).contains(&d.value)
            || d.max_discount.is_some_and(|n| n < 1)
            || d.min_amount < 0
            || d.per_customer_limit < 0
        {
            return Err(invalid("value"));
        }
        if !matches!(d.kind.as_str(), "percent" | "fixed") {
            return Err(invalid("kind"));
        }
        if d.kind == "percent" && d.value > 100 {
            return Err(Failure::Rule("percent_over_100"));
        }
        date(ctx, "starts_at", d.starts_at.as_deref()).await?;
        plans(ctx, &mut d.plan_ids, "plans", "plan_not_found").await?;
        plans(
            ctx,
            &mut d.account_plan_ids,
            "account_plans",
            "account_plan_not_found",
        )
        .await?;
        telegram = d.customer_telegram_id;
        let mut values = json!(d);
        values["customer_id"] = if let Some(tg) = telegram {
            if tg <= 0 {
                return Err(invalid("customer_telegram_id"));
            }
            let id: i64 =
                sqlx::query_scalar("SELECT id FROM customers WHERE shop_id=$1 AND telegram_id=$2")
                    .bind(ctx.shop)
                    .bind(tg)
                    .fetch_optional(&mut *ctx.db)
                    .await?
                    .ok_or(Failure::Rule("customer_not_found"))?;
            json!(id)
        } else {
            Value::Null
        };
        values
    };
    values
        .as_object_mut()
        .unwrap()
        .extend(json!(&common).as_object().unwrap().clone());
    let cols = format!("code,max_uses,expires_at,note,is_active,{extra}");
    if let Some((count, prefix)) = batch {
        return bulk(ctx, table, entity, &cols, values, count, prefix).await;
    }
    let src = format!("jsonb_populate_record(NULL::{table},$2::jsonb)");
    let sql = if r.id.is_some() {
        format!(
            "UPDATE {table} t SET ({cols})=(SELECT {cols} FROM {src}) WHERE shop_id=$1 AND id=$3 RETURNING to_jsonb(t)"
        )
    } else {
        format!(
            "INSERT INTO {table} AS t(shop_id,created_at,used_count,{cols}) SELECT $1,now(),0,{cols} FROM {src} ON CONFLICT(shop_id,code) DO NOTHING RETURNING to_jsonb(t)"
        )
    };
    let mut q = sqlx::query_scalar(&sql).bind(ctx.shop).bind(&values);
    if let Some(id) = r.id {
        q = q.bind(id)
    }
    let mut row: Value = q
        .fetch_optional(&mut *ctx.db)
        .await?
        .ok_or(Failure::Conflict("code_exists"))?;
    timestamps::row(&mut row);
    let id = row["id"].as_i64().ok_or(Failure::Unavailable)?;
    let verb = if r.id.is_some() { "update" } else { "create" };
    if common.is_active
        && let Some(cid) = row["customer_id"].as_i64()
        && !prior.as_ref().is_some_and(|p| p["customer_id"] == cid)
    {
        let mut key = format!("discount:{id}:private");
        if r.id.is_some() {
            key.push_str(&format!(":{cid}"))
        }
        queue::enqueue(
            ctx.db,
            queue::Job {
                shop: Some(ctx.shop),
                queue: "notify",
                kind: "private_code",
                payload: &json!({"customer_id":cid,"code":code}),
                dedupe: Some(&key),
                maximum: 8,
                delay_seconds: 0.,
            },
            ctx.cid,
        )
        .await?;
    }
    ctx.audit(
        &format!("{entity}.{verb}"),
        entity,
        Some(id),
        prior,
        Some(row.clone()),
    )
    .await?;
    Ok(project(&row, &cols, gift, telegram))
}
fn project(row: &Value, cols: &str, gift: bool, telegram: Option<i64>) -> Value {
    let mut out = json!({});
    for key in cols.split(',').chain(["id", "created_at", "used_count"]) {
        if key != "customer_id" {
            out[key] = row[key].clone()
        }
    }
    if !gift {
        out["customer_telegram_id"] = json!(telegram)
    }
    out
}

const ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

async fn bulk(
    ctx: &mut Context<'_>,
    table: &str,
    entity: &str,
    cols: &str,
    values: Value,
    count: usize,
    prefix: String,
) -> Result<Value> {
    let mut rows = Vec::with_capacity(count);
    let mut seen = std::collections::HashSet::new();
    let mut random = vec![0u8; count * 8];
    getrandom::getrandom(&mut random).map_err(|_| Failure::Unavailable)?;
    for bytes in random.as_chunks::<8>().0 {
        let mut code = prefix.clone();
        code.extend(bytes.iter().map(|b| ALPHABET[usize::from(b & 31)] as char));
        if !seen.insert(code.clone()) {
            return Err(Failure::Conflict("code_exists"));
        }
        let mut row = values.clone();
        row["code"] = json!(code);
        rows.push(row);
    }
    // Only static table and column lists from save() are interpolated. The transaction
    // rolls back every insert on collision, including differently cased legacy codes.
    let sql=format!("INSERT INTO {table} AS t(shop_id,created_at,used_count,{cols})
      SELECT $1,now(),0,{cols} FROM jsonb_populate_recordset(NULL::{table},$2::jsonb) candidate
      WHERE NOT EXISTS(SELECT 1 FROM {table} old WHERE old.shop_id=$1 AND lower(old.code)=lower(candidate.code))
      ON CONFLICT DO NOTHING RETURNING to_jsonb(t)");
    let mut saved: Vec<Value> = sqlx::query_scalar(&sql)
        .bind(ctx.shop)
        .bind(json!(rows))
        .fetch_all(&mut *ctx.db)
        .await?;
    if saved.len() != count {
        return Err(Failure::Conflict("code_exists"));
    }
    let gift = entity == "gift";
    let mut items = Vec::with_capacity(count);
    let mut codes = Vec::with_capacity(count);
    for row in &mut saved {
        timestamps::row(row);
        codes.push(row["code"].clone());
        items.push(project(row, cols, gift, None));
    }
    let mut summary = json!({"count":count,"prefix":prefix});
    for field in if gift {
        &["amount"][..]
    } else {
        &["kind", "value"][..]
    } {
        summary[*field] = values[*field].clone()
    }
    ctx.audit(
        &format!("{entity}.bulk_create"),
        entity,
        None,
        None,
        Some(summary),
    )
    .await?;
    Ok(json!({"items":items,"codes":codes}))
}
