use super::*;
const MISSING: Fail = Fail(404, "order_not_found");
pub(super) async fn execute(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    order: i64,
    cancel: bool,
) -> Result<Value> {
    if cancel {
        let status: String = sqlx::query_scalar(
            "SELECT status FROM orders WHERE shop_id=$1 AND customer_id=$2 AND id=$3 FOR UPDATE",
        )
        .bind(shop)
        .bind(id)
        .bind(order)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(MISSING)?;
        if status == "pending" {
            sqlx::query("UPDATE orders SET status='canceled',error='canceled',updated_at=now() WHERE shop_id=$1 AND customer_id=$2 AND id=$3 AND status='pending'")
 .bind(shop).bind(id).bind(order).execute(&mut **tx).await?;
        }
        return Ok(json!({"ok":true}));
    }
    let mut item:Value=sqlx::query_scalar("SELECT row_to_json(o) FROM (
 SELECT id,kind,status,base_price,reseller_discount,code_discount,amount,service_id,plan_id,params,expires_at
 FROM orders WHERE shop_id=$1 AND customer_id=$2 AND id=$3)o").bind(shop).bind(id).bind(order).fetch_optional(&mut **tx).await?.ok_or(MISSING)?;
    let params = item["params"].take();
    if params["surprise"] == true {
        item["surprise"] = json!(true)
    }
    let mut public = json!({});
    for key in [
        "extra_gb",
        "extra_days",
        "credit",
        "label",
        "custom",
        "queued",
        "queued_until",
        "queued_start_at",
        "volume_only",
        "fixed_start",
        "follow_expiry",
        "combined_start",
        "national",
        "gb",
        "days",
        "users",
        "renew",
        "discounts",
    ] {
        if let Some(value) = params.get(key) {
            public[key] = value.clone()
        }
    }
    item["params"] = public;
    crate::timestamps::row(&mut item);
    Ok(json!({"order":item}))
}

pub(super) async fn pay(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    customer: i64,
    id: i64,
    body: Bytes,
) -> Result<Value> {
    let data: Value = serde_json::from_slice(&body).map_err(|_| BAD)?;
    let method = data["method"]
        .as_str()
        .filter(|s| {
            (2..=32).contains(&s.len())
                && s.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        })
        .ok_or(BAD)?;
    let status: String = sqlx::query_scalar(
        "SELECT status FROM orders WHERE shop_id=$1 AND customer_id=$2 AND id=$3 FOR UPDATE",
    )
    .bind(shop)
    .bind(customer)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(MISSING)?;
    if status != "pending" {
        return Err(Fail(409, "order_expired"));
    }
    if method != "wallet" {
        return Err(Fail(400, "payment_method_unavailable"));
    }
    // An error aborts the caller's entire transaction, including any provisional debit.
    match crate::management::settlement::settle(tx, shop, customer, id).await {
        Ok(None) => execute(tx, shop, customer, id, false).await,
        Ok(Some(key)) | Err(crate::sessions::Failure::Conflict(key)) => Err(Fail(400, key)),
        Err(_) => Err(DOWN),
    }
}
