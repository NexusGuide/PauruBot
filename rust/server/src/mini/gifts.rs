use super::*;
use pauru_server::wallet::{Operation, apply};
#[derive(serde::Deserialize)]
struct Gift {
    code: String,
}
const INVALID: Fail = Fail(400, "gift_invalid");
pub(super) async fn redeem(
    tx: &mut Transaction<'_, Postgres>,
    redis: &mut MultiplexedConnection,
    who: &Identity,
    id: i64,
    body: Bytes,
) -> Result<Value> {
    let Gift { code } = serde_json::from_slice(&body).map_err(|_| BAD)?;
    if !(1..=32).contains(&code.chars().count()) {
        return Err(BAD);
    }
    let shop = who.shop;
    shop::allow(tx, shop, "gifts")
        .await
        .map_err(|e| if e.0 == 403 { INVALID } else { e })?;
    if webapp::hit(redis, &format!("rl:gift:{shop}:{}", who.user.id), 3600)
        .await
        .map_err(|_| DOWN)?
        > 10
    {
        return Err(Fail(400, "gift_too_many_attempts"));
    }
    if code.trim().is_empty() {
        return Err(INVALID);
    }
    let (gift, name, amount, expired, spent, new_only): (i64, String, i64, bool, bool, bool) =
        sqlx::query_as(
            "SELECT id::bigint,code,amount::bigint,coalesce(expires_at<=clock_timestamp(),false),
 coalesce(used_count>=max_uses,false),new_customers_only FROM gift_codes
 WHERE shop_id=$1 AND lower(code)=$2 AND is_active ORDER BY id LIMIT 1 FOR UPDATE",
        )
        .bind(shop)
        .bind(code.trim().to_lowercase())
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(INVALID)?;
    if expired {
        return Err(Fail(400, "gift_expired"));
    }
    if spent {
        return Err(Fail(400, "gift_used_up"));
    }
    if new_only && sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM orders WHERE shop_id=$1 AND customer_id=$2 AND status IN ('paid','provisioning','completed') AND (amount>0 OR code_discount>0))").bind(shop).bind(id).fetch_one(&mut **tx).await?{return Err(Fail(400,"gift_new_only"))}
    let added = sqlx::query(
        "INSERT INTO gift_redemptions(shop_id,code_id,customer_id,amount,created_at)
VALUES($1,$2,$3,$4,now()) ON CONFLICT(code_id,customer_id) DO NOTHING",
    )
    .bind(shop)
    .bind(gift)
    .bind(id)
    .bind(amount)
    .execute(&mut **tx)
    .await?;
    if added.rows_affected() != 1 {
        return Err(Fail(400, "gift_already_used"));
    }
    sqlx::query("UPDATE gift_codes SET used_count=used_count+1 WHERE id=$1 AND shop_id=$2")
        .bind(gift)
        .bind(shop)
        .execute(&mut **tx)
        .await?;
    let posted = apply(
        tx,
        shop,
        id,
        amount,
        Operation::Reward {
            key: &format!("gift:{gift}:{id}"),
            separate: false,
            memo: Some(&format!("gift {name}")),
        },
    )
    .await
    .map_err(|_| DOWN)?
    .ok_or(DOWN)?;
    if !posted.created {
        return Err(Fail(400, "gift_already_used"));
    }
    let balance:i64=sqlx::query_scalar("SELECT balance::bigint FROM ledger_accounts WHERE shop_id=$1 AND customer_id=$2 AND code=$3").bind(shop).bind(id).bind(format!("wallet:{id}")).fetch_one(&mut **tx).await?;
    Ok(json!({"amount":amount,"balance":balance}))
}
