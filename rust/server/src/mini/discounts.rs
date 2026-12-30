use super::*;
use pauru_core::{
    operations::{current_tier, next_tier},
    pricing::{Discount, code_discount},
};
pub(super) async fn list(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    q: &HashMap<String, String>,
) -> Result<Value> {
    let mut amount = None;
    let mut plan = None;
    let mut wholesale = 0;
    if let Some(raw) = q.get("order_id") {
        let oid = raw.parse::<i64>().ok().filter(|v| *v > 0).ok_or(BAD)?;
        let (open,price,p,floor):(bool,i64,Option<i64>,i64)=sqlx::query_as("SELECT status IN ('pending','awaiting_payment') AND left(kind,8)<>'account_',amount::bigint+coalesce(code_discount,0),plan_id::bigint,coalesce((params->>'wholesale')::bigint,0) FROM orders WHERE shop_id=$1 AND customer_id=$2 AND id=$3").bind(shop).bind(id).bind(oid).fetch_optional(&mut **tx).await?.ok_or(Fail(404,"order_not_found"))?;
        if open {
            amount = Some(price);
            plan = p;
            wholesale = floor;
        }
    }
    let (cfg,reseller,standing,points,spent):(Value,bool,i32,i64,i64)=sqlx::query_as("SELECT
 (SELECT coalesce(jsonb_object_agg(key,value),'{}'::jsonb) FROM shop_settings WHERE shop_id=$1 AND key IN ('loyalty_enabled','loyalty_tiers','club_tiers','discounts_enabled')),
 r.id IS NOT NULL,CASE WHEN r.id IS NULL THEN greatest(0,least(50,coalesce(c.tier_percent,0))) ELSE greatest(0,least(100,coalesce(r.discount_override,CASE WHEN g.is_active THEN g.discount_percent END,0))) END,
 c.club_points::bigint,c.total_spent::bigint FROM customers c LEFT JOIN reseller_profiles r ON r.customer_id=c.id AND r.shop_id=c.shop_id AND r.is_active AND (r.expires_at IS NULL OR r.expires_at>now())
 LEFT JOIN reseller_groups g ON g.id=r.group_id AND g.shop_id=c.shop_id WHERE c.shop_id=$1 AND c.id=$2").bind(shop).bind(id).fetch_one(&mut **tx).await?;
    let mut view = json!({"tier":null,"next_tier":null,"codes":[]});
    if !reseller && cfg["loyalty_enabled"] == true {
        let tiers = cfg["loyalty_tiers"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let club = cfg["club_tiers"] == true;
        let score = if club { points } else { spent };
        let thresholds: Vec<_> = tiers
            .iter()
            .map(|t| t["min_spent"].as_i64().unwrap_or_default())
            .collect();
        let project = |i: usize| json!({"title":tiers[i]["title"],"percent":tiers[i]["percent"]});
        if let Some(i) = current_tier(thresholds.clone(), score) {
            view["tier"] = project(i)
        }
        if let Some(i) = next_tier(thresholds, score) {
            view["next_tier"] = project(i);
            view["next_tier"]["remaining"] = json!(
                tiers[i]["min_spent"]
                    .as_i64()
                    .unwrap_or_default()
                    .saturating_sub(score)
            );
            if club {
                view["next_tier"]["points"] = json!(true)
            }
        }
    }
    if cfg["discounts_enabled"] == false {
        view["enabled"] = json!(false);
        return Ok(view);
    }
    let mut codes: Vec<Value> = sqlx::query_scalar(include_str!("discounts.sql"))
        .bind(shop)
        .bind(id)
        .bind(amount)
        .bind(plan)
        .fetch_all(&mut **tx)
        .await?;
    for c in &mut codes {
        crate::timestamps::row(c);
        if let Some(price) = amount {
            let fits = c["reason"].is_null();
            c["fits"] = json!(fits);
            if fits {
                let value = c["value"].as_i64().ok_or(BAD)?;
                let discount = if c["kind"] == "fixed" {
                    Discount::Fixed(value)
                } else {
                    Discount::Percent(value)
                };
                let saving = code_discount(price, discount, c["max_discount"].as_i64());
                c["saving"] = json!(saving.min(price.saturating_sub(wholesale.max(0)).max(0)));
            }
        }
    }
    if amount.is_some() {
        codes.sort_by_key(|c| {
            (
                c["fits"] != true,
                std::cmp::Reverse(c["saving"].as_i64().unwrap_or_default()),
            )
        })
    }
    view["codes"] = Value::Array(codes);
    view["standing_percent"] = json!(standing);
    view["reseller"] = json!(reseller);
    Ok(view)
}
