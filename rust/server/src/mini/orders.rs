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
