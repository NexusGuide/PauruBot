use super::*;
use pauru_core::operations::{referral_cash, referral_config, referral_interval};
use pauru_server::queue;

pub(super) async fn claim(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    user: i64,
) -> Result<Value> {
    let cfg:Value=sqlx::query_scalar("SELECT coalesce(jsonb_object_agg(key,value),'{}') FROM shop_settings WHERE shop_id=$1 AND key LIKE 'referral_%'").bind(shop).fetch_one(&mut **tx).await?;
    let mode = cfg["referral_reward_mode"].as_str().unwrap_or("cash");
    if !referral_config(cfg["referral_enabled"] != false, mode) {
        return Err(Fail(409, "referral_config_off"));
    }
    let every = referral_interval(cfg["referral_config_every"].as_i64().unwrap_or(0));
    let counts = cfg["referral_config_counts"].as_str().unwrap_or("purchase");
    let mut params = json!({"referral_claim":true,"label":"invite"});
    let unavailable = || Fail(409, "referral_config_unavailable");
    let (plan, reward) = if cfg["referral_config_source"] == "custom" {
        let gb = cfg["referral_config_gb"].as_i64().unwrap_or(5);
        let days = cfg["referral_config_days"].as_i64().unwrap_or(30);
        let panel = cfg["referral_config_panel_id"]
            .as_i64()
            .ok_or_else(unavailable)?;
        if !(1..=10000).contains(&gb) || !(1..=3650).contains(&days) {
            return Err(unavailable());
        }
        sqlx::query("SELECT id FROM panels WHERE id=$1 AND shop_id=$2 AND is_active AND NOT national_mode FOR SHARE").bind(panel).bind(shop).fetch_optional(&mut **tx).await?.ok_or_else(unavailable)?;
        params["custom"] = json!({"gb":gb,"days":days});
        params["panel_id"] = json!(panel);
        (None, json!({"gb":gb,"days":days,"plan_title":null}))
    } else {
        let id = cfg["referral_config_plan_id"]
            .as_i64()
            .ok_or_else(unavailable)?;
        let reward:Value=sqlx::query_scalar("SELECT json_build_object('gb',p.data_gb,'days',p.days,'plan_title',p.title) FROM plans p
            WHERE p.id=$1 AND p.shop_id=$2 AND p.is_active AND (p.panel_id IS NULL OR EXISTS(SELECT FROM panels WHERE id=p.panel_id AND shop_id=$2 AND is_active AND NOT national_mode)) FOR SHARE OF p")
            .bind(id).bind(shop).fetch_optional(&mut **tx).await?.ok_or_else(unavailable)?;
        (Some(id), reward)
    };
    sqlx::query("SELECT id FROM customers WHERE shop_id=$1 AND id=$2 AND NOT is_banned FOR UPDATE")
        .bind(shop)
        .bind(user)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(Fail(409, "referral_config_off"))?;
    let (counted,spent,recent):(i64,i64,bool)=sqlx::query_as("SELECT
        (SELECT count(*) FROM customers WHERE shop_id=$1 AND referrer_id=$2 AND NOT is_banned AND ($3 OR referral_counted_at IS NOT NULL)),
        (SELECT coalesce(sum(c.invites),0)::bigint FROM referral_claims c JOIN orders o ON o.id=c.order_id AND o.shop_id=c.shop_id WHERE c.shop_id=$1 AND c.customer_id=$2 AND o.status NOT IN ('failed','canceled','refunded')),
        EXISTS(SELECT FROM referral_claims WHERE shop_id=$1 AND customer_id=$2 AND created_at>=statement_timestamp()-interval '5 seconds')")
        .bind(shop).bind(user).bind(counts=="join").fetch_one(&mut **tx).await?;
    let left = counted - spent - every;
    if left < 0 {
        return Err(Fail(409, "referral_config_not_enough"));
    }
    if recent {
        return Err(Fail(409, "referral_config_wait"));
    }
    let order:i64=sqlx::query_scalar("INSERT INTO orders(shop_id,customer_id,kind,params,status,source,amount,base_price,reseller_discount,code_discount,paid_at,created_at,updated_at,plan_id)
        VALUES($1,$2,'purchase',$3,'paid','referral',0,0,0,0,now(),now(),now(),$4) RETURNING id::bigint")
        .bind(shop).bind(user).bind(params).bind(plan).fetch_one(&mut **tx).await?;
    sqlx::query("INSERT INTO referral_claims(shop_id,customer_id,invites,order_id,created_at) VALUES($1,$2,$3,$4,statement_timestamp())")
        .bind(shop).bind(user).bind(every).bind(order).execute(&mut **tx).await?;
    queue::enqueue(
        tx,
        queue::Job {
            shop: Some(shop),
            queue: "provision",
            kind: "order",
            payload: &json!({"order_id":order}),
            dedupe: Some(&format!("order:{order}:provision")),
            maximum: 8,
            delay_seconds: 0.,
        },
        None,
    )
    .await?
    .ok_or(DOWN)?;
    Ok(
        json!({"cash":referral_cash(mode),"order_id":order,"config":{"every":every,"counted":counted,"available":left/every,"progress":left%every,"counts":counts,"reward":reward}}),
    )
}
