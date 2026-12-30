use super::*;

pub(super) async fn status(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
) -> Result<Value> {
    // Limit only the history, since older approvals and pending submissions still count.
    let (cfg,trust,approved,pending,items):(Value,String,bool,bool,Value)=sqlx::query_as(
        "SELECT
        (SELECT coalesce(jsonb_object_agg(key,value),'{}'::jsonb) FROM shop_settings
         WHERE shop_id=$1 AND key IN ('card_verify_enabled','card_verify_min_amount')),
        c.card_trust,
        EXISTS(SELECT FROM verified_cards WHERE shop_id=$1 AND customer_id=$2 AND status='approved'),
        EXISTS(SELECT FROM verified_cards WHERE shop_id=$1 AND customer_id=$2 AND status='pending'),
        (SELECT coalesce(jsonb_agg(to_jsonb(t) ORDER BY t.id DESC),'[]'::jsonb)
         FROM (SELECT id,masked,status FROM verified_cards WHERE shop_id=$1 AND customer_id=$2
         ORDER BY id DESC LIMIT 20)t)
        FROM customers c WHERE shop_id=$1 AND id=$2"
    ).bind(shop).bind(id).fetch_one(&mut **tx).await?;
    let enabled = cfg["card_verify_enabled"] == true;
    let blocked = trust == "blocked";
    let trusted = trust == "trusted";
    Ok(
        json!({"enabled":enabled,"min_amount":cfg["card_verify_min_amount"].as_i64().unwrap_or_default(),
    "blocked":blocked,"trusted":trusted,"approved":approved,
    "can_submit":enabled && !trusted && !blocked && !approved && !pending,"items":items}),
    )
}
