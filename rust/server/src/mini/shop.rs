use super::*;
const LOCKED: Fail = Fail(403, "feature_locked_by_parent");

async fn allow(tx: &mut Transaction<'_, Postgres>, shop: i64, key: &str) -> Result<()> {
    let enabled:bool=sqlx::query_scalar("SELECT parent_id IS NULL OR (NOT ($2='card_payments' AND coalesce(s.own_mode,'')='partner_panels') AND coalesce(
 (SELECT (value->>$2::text)::boolean FROM shop_settings WHERE shop_id=s.id AND key='child_bot_features' AND jsonb_typeof(value::jsonb->$2::text)='boolean'),
 (SELECT (value->>$2::text)::boolean FROM shop_settings WHERE shop_id=s.parent_id AND key='child_bot_default_features' AND jsonb_typeof(value::jsonb->$2::text)='boolean'),true))
 FROM shops s WHERE s.id=$1").bind(shop).bind(key).fetch_one(&mut **tx).await?;
    if enabled { Ok(()) } else { Err(LOCKED) }
}

pub(super) async fn remove_plan(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    staff: i64,
    id: i64,
) -> Result<Value> {
    allow(tx, shop, "manual_plans").await?;
    let mut item:Value=sqlx::query_scalar("SELECT json_build_object('id',id,'panel_id',panel_id,'title',title,'data_gb',data_gb,'days',days,'price',price,
 'group_ids',panel_options->'group_ids','is_active',is_active,'renewable',renewable,'sold',0)
 FROM plans WHERE shop_id=$1 AND id=$2 FOR UPDATE").bind(shop).bind(id).fetch_optional(&mut **tx).await?.ok_or(Fail(404,"not_found"))?;
    item["group_ids"] = json!(
        item["group_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|g| g
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| g.to_string()))
            .collect::<Vec<_>>()
    );
    let used:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM services WHERE plan_id=$1) OR EXISTS(SELECT FROM orders WHERE plan_id=$1)").bind(id).fetch_one(&mut **tx).await?;
    let action = if used {
        "own.plan.hide"
    } else {
        "own.plan.delete"
    };
    sqlx::query("INSERT INTO audit_log(shop_id,actor_type,actor_id,action,entity,entity_id,after,ip,created_at)
 VALUES($1,'staff',$2,$3,'plan',$4,$5,'telegram-webapp',now())").bind(shop).bind(staff).bind(action).bind(id).bind(&item).execute(&mut **tx).await?;
    if used {
        sqlx::query("UPDATE plans SET is_active=false,updated_at=now() WHERE shop_id=$1 AND id=$2")
            .bind(shop)
            .bind(id)
            .execute(&mut **tx)
            .await?;
        item["is_active"] = json!(false);
        return Ok(json!({"deleted":false,"plan":item}));
    }
    sqlx::query("DELETE FROM plans WHERE shop_id=$1 AND id=$2")
        .bind(shop)
        .bind(id)
        .execute(&mut **tx)
        .await?;
    Ok(json!({"deleted":true}))
}

#[derive(serde::Deserialize)]
struct Card {
    number: String,
    holder: String,
    #[serde(default = "hour")]
    order_expire_minutes: i32,
}
fn hour() -> i32 {
    60
}
fn parse(input: &Card) -> Result<(String, String)> {
    if !(1..=40).contains(&input.number.chars().count())
        || !(2..=64).contains(&input.holder.chars().count())
    {
        return Err(BAD);
    }
    let raw = pauru_core::display::latin(&format!("{} {}", input.number, input.holder));
    let raw = raw.trim_start();
    let iban = raw.get(..2).is_some_and(|s| s.eq_ignore_ascii_case("IR"));
    let raw = if iban { &raw[2..] } else { raw };
    let end = raw
        .find(|c: char| !c.is_ascii_digit() && !c.is_whitespace() && c != '-')
        .unwrap_or(raw.len());
    let digits = pauru_core::operations::card_digits(&raw[..end]);
    let number = if iban && digits.len() == 24 {
        format!("IR{digits}")
    } else if !iban && digits.len() == 16 && pauru_core::operations::card_valid(&digits) {
        digits
    } else {
        return Err(Fail(422, "card_number_invalid"));
    };
    let holder: String = raw[end..]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(64)
        .collect();
    if holder.chars().count() < 2 {
        return Err(Fail(422, "card_holder_required"));
    }
    if !matches!(
        input.order_expire_minutes,
        15 | 30 | 60 | 120 | 240 | 720 | 1440
    ) {
        return Err(Fail(422, "invalid_value"));
    }
    Ok((number, holder))
}

pub(super) async fn payment(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    staff: i64,
    body: Option<Bytes>,
) -> Result<Value> {
    let Some(raw) = body else {
        let cfg:Value=sqlx::query_scalar("SELECT coalesce(jsonb_object_agg(key,value),'{}'::jsonb) FROM shop_settings WHERE shop_id=$1 AND key IN ('card_accounts','order_expire_minutes')").bind(shop).fetch_one(&mut **tx).await?;
        let card = cfg["card_accounts"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| c["number"].as_str().is_some_and(|s| !s.is_empty()))
            .map(|c| json!({"number":c["number"],"holder":c["holder"].as_str().unwrap_or("")}));
        return Ok(
            json!({"card":card,"order_expire_minutes":cfg["order_expire_minutes"].as_i64().unwrap_or(60)}),
        );
    };
    let managed: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT FROM partner_bot_configs WHERE shop_id=$1)")
            .bind(shop)
            .fetch_one(&mut **tx)
            .await?;
    if managed {
        return Err(Fail(403, "partner_payment_managed_by_parent"));
    }
    allow(tx, shop, "card_payments").await?;
    let input: Card = serde_json::from_slice(&raw).map_err(|_| BAD)?;
    let (number, holder) = parse(&input)?;
    let minutes = input.order_expire_minutes;
    let card = json!({"number":number,"holder":holder});
    let settings = json!({"card_accounts":[card],"card_enabled":true,"card_auto_approve":false,"order_expire_minutes":minutes});
    sqlx::query("INSERT INTO shop_settings(shop_id,key,value) SELECT $1,key,value FROM jsonb_each($2) ORDER BY key ON CONFLICT(shop_id,key) DO UPDATE SET value=excluded.value")
 .bind(shop).bind(settings).execute(&mut **tx).await?;
    let audit =
        json!({"card":format!("*{}",&number[number.len()-4..]),"order_expire_minutes":minutes});
    sqlx::query("INSERT INTO audit_log(shop_id,actor_type,actor_id,action,entity,entity_id,after,ip,created_at) VALUES($1,'staff',$2,'own.payment','shop',$1,$3,'telegram-webapp',now())").bind(shop).bind(staff).bind(audit).execute(&mut **tx).await?;
    Ok(json!({"card":card,"order_expire_minutes":minutes}))
}
