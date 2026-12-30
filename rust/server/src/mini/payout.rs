use super::*;
#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct Input {
    method: Option<String>,
    value: String,
    holder: String,
    amount: i64,
    destination: String,
    holder_name: String,
}
pub(super) async fn execute(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    op: Op,
    body: Bytes,
) -> Result<Value> {
    let (parent,customer,min,hold,dest):(i64,i64,i64,i64,Value)=sqlx::query_as("SELECT parent_shop_id::bigint,customer_id::bigint,min_payout_amount::bigint,settlement_hold_days::bigint,coalesce(payout_destination::jsonb,'{}') FROM partner_bot_configs WHERE shop_id=$1 FOR UPDATE").bind(shop).fetch_optional(&mut **tx).await?.ok_or(Fail(404,"partner_not_found"))?;
    let input: Input = if op == Op::Payouts {
        Input::default()
    } else {
        serde_json::from_slice(&body).map_err(|_| BAD)?
    };
    let method = input.method.as_deref().unwrap_or("card");
    if !(matches!(method, "card" | "sheba" | "usdt")
        || (op == Op::RequestPayout && method == "parent_wallet"))
    {
        return Err(BAD);
    }
    if op == Op::Destination {
        if !(4..=160).contains(&input.value.chars().count()) || input.holder.chars().count() > 96 {
            return Err(BAD);
        }
        let value =
            json!({"method":method,"value":input.value.trim(),"holder":input.holder.trim()});
        sqlx::query("UPDATE partner_bot_configs SET payout_destination=$2,updated_at=now() WHERE shop_id=$1").bind(shop).bind(&value).execute(&mut **tx).await?;
        return Ok(json!({"payout_destination":value}));
    }
    let (_, summary): (i64, Value) =
        sqlx::query_as(include_str!("../management/partners/summary.sql"))
            .bind(parent)
            .bind(shop)
            .fetch_one(&mut **tx)
            .await?;
    if op == Op::Payouts {
        let mut items:Vec<Value>=sqlx::query_scalar("SELECT to_jsonb(t) FROM (SELECT id,amount,method,destination,status,reference,admin_note,created_at FROM partner_payout_requests WHERE shop_id=$1 AND parent_shop_id=$2 ORDER BY id DESC LIMIT 50)t").bind(shop).bind(parent).fetch_all(&mut **tx).await?;
        for row in &mut items {
            crate::timestamps::row(row)
        }
        return Ok(
            json!({"min_payout_amount":min,"settlement_hold_days":hold,"payout_destination":dest,"summary":summary,"items":items}),
        );
    }
    if input.amount <= 0
        || input.destination.chars().count() > 160
        || input.holder_name.chars().count() > 96
    {
        return Err(BAD);
    }
    if input.amount < min {
        return Ok(json!({"detail":{"error":"payout_below_minimum","min_amount":min}}));
    }
    let pending:i64=sqlx::query_scalar("SELECT coalesce(sum(amount),0)::bigint FROM partner_payout_requests WHERE shop_id=$1 AND status='pending'").bind(shop).fetch_one(&mut **tx).await?;
    let available = summary["remaining_payable"]
        .as_i64()
        .ok_or(BAD)?
        .saturating_sub(pending)
        .max(0);
    if input.amount > available {
        return Ok(json!({"detail":{"error":"payout_exceeds_available","available":available}}));
    }
    let field = |raw: String, key: &str, n| {
        if raw.is_empty() {
            dest[key].as_str().unwrap_or_default()
        } else {
            &raw
        }
        .trim()
        .chars()
        .take(n)
        .collect::<String>()
    };
    let to = field(input.destination, "value", 160);
    if method != "parent_wallet" && to.is_empty() {
        return Ok(json!({"detail":{"error":"payout_destination_required"}}));
    }
    Ok(sqlx::query_scalar("INSERT INTO partner_payout_requests(parent_shop_id,shop_id,customer_id,amount,method,destination,holder_name,status,reference,admin_note,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,'pending','','',now()) RETURNING jsonb_build_object('id',id,'amount',amount,'status',status)").bind(parent).bind(shop).bind(customer).bind(input.amount).bind(method).bind(to).bind(field(input.holder_name,"holder",96)).fetch_one(&mut **tx).await?)
}
