use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use pauru_server::wallet;
use redis::AsyncCommands;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

fn normalize(s: &str) -> String {
    s.trim()
        .trim_start_matches('@')
        .chars()
        .filter(|v| !matches!(v, ',' | '٬'))
        .map(|v| match v {
            '۰'..='۹' => char::from_u32(v as u32 - '۰' as u32 + 48).unwrap(),
            '٠'..='٩' => char::from_u32(v as u32 - '٠' as u32 + 48).unwrap(),
            _ => v,
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

pub(super) async fn confirm(
    r: Request<'_>,
    staff: i64,
    id: i64,
    amount: i64,
    required: bool,
    enforced: bool,
) -> Result<Option<Value>> {
    let action = if matches!(r.op, ConfirmVoid | VoidPayment) {
        "payment.void"
    } else {
        "order.refund"
    };
    let key = format!("confirm:staff:{staff}:{action}:{id}");
    let phrase = amount.to_string();
    let digest = |s: &str| format!("{:x}", Sha256::digest(s.as_bytes()));
    let denied = Failure::HttpError(428, "confirmation_required");
    if matches!(r.op, ConfirmRefund | ConfirmVoid) {
        let mut bytes = [0; 18];
        getrandom::getrandom(&mut bytes).map_err(|_| Failure::Unavailable)?;
        let token = URL_SAFE_NO_PAD.encode(bytes);
        let mut redis = r
            .app
            .cache
            .get_multiplexed_async_connection()
            .await
            .map_err(|_| Failure::Unavailable)?;
        redis
            .set_ex::<_, _, ()>(key, json!({"t":digest(&token),"p":phrase}).to_string(), 300)
            .await
            .map_err(|_| Failure::Unavailable)?;
        return Ok(Some(
            json!({"action":action,"phrase":phrase,"token":token,"expires_in":300,"required":required}),
        ));
    }
    for (field, max) in [("confirm_token", 64), ("confirm_text", 128)] {
        if !r.body[field].is_null()
            && r.body[field]
                .as_str()
                .is_none_or(|s| s.chars().count() > max)
        {
            return Err(Failure::Invalid(vec![field]));
        }
    }
    if required && enforced {
        let Some(token) = r.body["confirm_token"].as_str().filter(|s| !s.is_empty()) else {
            return Err(denied);
        };
        let mut redis = r
            .app
            .cache
            .get_multiplexed_async_connection()
            .await
            .map_err(|_| Failure::Unavailable)?;
        let raw: Option<String> = redis::cmd("GETDEL")
            .arg(key)
            .query_async(&mut redis)
            .await
            .map_err(|_| Failure::Unavailable)?;
        let value: Value = raw
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let hash = value["t"].as_str().unwrap_or_default();
        if !bool::from(hash.as_bytes().ct_eq(digest(token).as_bytes()))
            || value["p"] != phrase
            || normalize(r.body["confirm_text"].as_str().unwrap_or_default()) != phrase
        {
            return Err(denied);
        }
    }
    Ok(None)
}

pub(super) async fn process(
    db: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    shop: i64,
    staff: i64,
    r: Request<'_>,
) -> Result<Value> {
    let id = r.id.ok_or(Failure::NotFound)?;
    let (customer, amount, status): (i64, i64, String) = sqlx::query_as(
        "SELECT customer_id,amount,status FROM orders WHERE shop_id=$1 AND id=$2 FOR UPDATE",
    )
    .bind(shop)
    .bind(id)
    .fetch_optional(&mut **db)
    .await?
    .ok_or(Failure::NotFound)?;
    if amount <= 0 || !matches!(status.as_str(), "completed" | "failed") {
        return Err(Failure::Conflict("not_refundable"));
    }
    let cfg:Value=sqlx::query_scalar("SELECT coalesce(jsonb_object_agg(key,value),'{}') FROM shop_settings WHERE shop_id=$1 AND key IN ('typed_confirm_enabled','typed_confirm_refund_min')").bind(shop).fetch_one(&mut **db).await?;
    let threshold = match cfg.get("typed_confirm_refund_min") {
        None => Some(1_000_000),
        Some(Value::Null) => None,
        Some(v) => Some(v.as_i64().ok_or(Failure::Unavailable)?),
    };
    if let Some(challenge) = confirm(
        r,
        staff,
        id,
        amount,
        threshold.is_some_and(|n| amount >= n),
        cfg["typed_confirm_enabled"] == true,
    )
    .await?
    {
        return Ok(challenge);
    }
    let actor = format!("staff:{staff}");
    wallet::apply(
        db,
        shop,
        customer,
        amount,
        wallet::Operation::Refund {
            order: id,
            actor: Some(&actor),
        },
    )
    .await
    .map_err(|_| Failure::Unavailable)?;
    let mut order:Value=sqlx::query_scalar("WITH o AS (UPDATE orders SET status='refunded',updated_at=now() WHERE id=$1 AND shop_id=$2 RETURNING id,customer_id,kind,status,plan_id,service_id,base_price,reseller_discount,code_discount,amount,source,error,created_at,paid_at,completed_at) SELECT to_jsonb(o) FROM o").bind(id).bind(shop).fetch_one(&mut **db).await?;
    timestamps::row(&mut order);
    let mut ctx = Context {
        db,
        shop,
        staff,
        cid: r.cid,
    };
    points(&mut ctx, customer, id).await?;
    ctx.audit(
        "order.refund",
        "order",
        Some(id),
        None,
        Some(json!({"amount":amount})),
    )
    .await?;
    actions::queue_job(
        &mut ctx,
        "notify",
        "wallet_adjusted",
        json!({"customer_id":customer,"delta":amount}),
        None,
    )
    .await?;
    Ok(json!({"order":order}))
}

pub(super) async fn points(ctx: &mut Context<'_>, customer: i64, id: i64) -> Result<()> {
    let shop = ctx.shop;
    let prior:Option<(i64,String)>=sqlx::query_as("SELECT e.delta::bigint,coalesce(nullif(c.locale,''),'fa') FROM customers c JOIN club_entries e ON e.customer_id=c.id AND e.shop_id=c.shop_id WHERE c.shop_id=$1 AND c.id=$2 AND e.event=$3 AND e.delta<>0 AND NOT EXISTS(SELECT FROM club_entries WHERE shop_id=$1 AND customer_id=$2 AND event=$4) FOR UPDATE OF c")
    .bind(shop).bind(customer).bind(format!("order:{id}")).bind(format!("refund:{id}")).fetch_optional(&mut *ctx.db).await?;
    if let Some((delta, locale)) = prior {
        let reason = format!(
            "{} #{id}",
            pauru_core::messages::lookup(&locale, "sale_points_refund")
        );
        sqlx::query("WITH member AS (UPDATE customers SET club_points=club_points-$3::bigint WHERE shop_id=$1 AND id=$2 RETURNING club_points) INSERT INTO club_entries(shop_id,customer_id,delta,balance,event,reason,created_at) SELECT $1,$2,-$3::bigint,club_points,$4,$5,now() FROM member")
        .bind(shop).bind(customer).bind(delta).bind(format!("refund:{id}")).bind(reason).execute(&mut *ctx.db).await?;
    }
    Ok(())
}
