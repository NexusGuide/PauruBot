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
    let gift = r.op == SaveGift;
    let (table, entity, extra) = if gift {
        ("gift_codes", "gift", "amount,new_customers_only")
    } else {
        (
            "discount_codes",
            "discount",
            "kind,value,max_discount,min_amount,per_customer_limit,plan_ids,account_plan_ids,first_purchase_only,sticky,starts_at,customer_id",
        )
    };
    let common: Common = serde_json::from_value(r.body.clone()).map_err(|_| invalid("code"))?;
    let code = &common.code;
    if !(if gift { 4 } else { 2 }..=32).contains(&code.len())
        || !code
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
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
    if sqlx::query_scalar::<_, bool>(&exists)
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
        let g: Gift = serde_json::from_value(r.body.clone()).map_err(|_| invalid("amount"))?;
        if !(1000..=10_000_000_000).contains(&g.amount) {
            return Err(invalid("amount"));
        }
        json!(g)
    } else {
        let mut d: Discount =
            serde_json::from_value(r.body.clone()).map_err(|_| invalid("value"))?;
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
    let mut out = json!({});
    for key in cols.split(',').chain(["id", "created_at", "used_count"]) {
        if key != "customer_id" {
            out[key] = row[key].clone()
        }
    }
    if !gift {
        out["customer_telegram_id"] = json!(telegram)
    }
    Ok(out)
}
