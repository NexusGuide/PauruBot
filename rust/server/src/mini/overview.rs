use super::*;
use crate::management::panel_access;

fn features(cfg: &Value, opts: &Value) -> Value {
    let number = |key: &str, fallback| cfg[key].as_i64().unwrap_or(fallback);
    let extra = |name: &str, flag: &str, default, cap| {
        let min = number(&format!("extra_{name}_min"), 0);
        let max = number(&format!("extra_{name}_max"), 0);
        json!({"enabled":cfg["extras_enabled"]!=false&&opts[flag]!=false,"price":number(&format!("extra_{name}_price"),default),
        "min":min,"max":max,"bounds":pauru_core::operations::extra_bounds(min,max,cap)})
    };
    let mode = cfg["renew_mode"].as_str().unwrap_or_default();
    json!({"trial":{"enabled":cfg["trial_enabled"]!=false,"gb":number("trial_gb",1),"days":number("trial_days",1),"daily_quota":number("trial_daily_quota",0)},
        "renew":{"enabled":opts["allow_renewals"]!=false,"carry":matches!(mode,"extend_carry"|"restart_carry")||(mode.is_empty()&&cfg["renew_resets_usage"]==false)},
        "extra_gb":extra("gb","sell_extra_volume",3000,10000),"extra_days":extra("day","sell_extra_days",2000,3650)})
}

pub(super) async fn overview(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    parent: Option<i64>,
) -> Result<Value> {
    let (mut out, cfg, opts): (Value, Value, Value) = sqlx::query_as(include_str!("overview.sql"))
        .bind(shop)
        .fetch_one(&mut **tx)
        .await?;
    out["features"] = features(&cfg, &opts);
    out["card"] = cfg["card_accounts"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["number"].as_str().is_some_and(|s| !s.is_empty()))
        .map(|c| json!({"number":c["number"],"holder":c["holder"].as_str().unwrap_or_default()}))
        .unwrap_or_default();
    let Some(parent) = parent else { return Ok(out) };
    let config:Option<Value>=sqlx::query_scalar("SELECT jsonb_build_object('commission_mode',commission_mode,'commission_percent',commission_percent,
    'min_price_per_gb',min_price_per_gb,'min_price_per_day',min_price_per_day,'allow_unlimited_gb',allow_unlimited_gb,
    'min_unlimited_gb_price',min_unlimited_gb_price,'allow_unlimited_days',allow_unlimited_days,'min_unlimited_days_price',min_unlimited_days_price,
    'allowed_gateways',allowed_gateways,'allow_trials',allow_trials,'hold_sales',hold_sales) FROM partner_bot_configs WHERE shop_id=$1 AND parent_shop_id=$2").bind(shop).bind(parent).fetch_optional(&mut **tx).await?;
    if let Some(mut config) = config {
        let summary = sqlx::query_scalar::<_, Value>(concat!(
            "SELECT summary FROM (",
            include_str!("../management/partners/summary.sql"),
            ") totals"
        ))
        .bind(parent)
        .bind(shop)
        .fetch_one(&mut **tx)
        .await?;
        let rows:Vec<(i64,i64,String,Value,i64,i64)>=sqlx::query_as("SELECT p.id::bigint,p.shop_id::bigint,p.name,b.allowed_group_ids,
        greatest(0,coalesce(b.min_price_per_gb_override,c.min_price_per_gb))::bigint,greatest(0,coalesce(b.min_price_per_day_override,c.min_price_per_day))::bigint
        FROM partner_panel_bindings b JOIN partner_bot_configs c ON c.shop_id=b.shop_id JOIN panels p ON p.id=coalesce(b.child_panel_id,b.parent_panel_id)
        AND p.shop_id=CASE WHEN b.child_panel_id IS NULL THEN c.parent_shop_id ELSE b.shop_id END
        WHERE b.shop_id=$1 AND b.is_active AND c.parent_shop_id=$2 ORDER BY b.id").bind(shop).bind(parent).fetch_all(&mut **tx).await?;
        let mut panels = Vec::new();
        for (id, owner, name, allowed, gb, day) in rows {
            let choices = panel_access::groups_for(tx, owner, Some(id))
                .await?
                .unwrap_or_default();
            let ids = choices
                .iter()
                .map(|g| g["id"].as_str().unwrap_or_default().to_owned())
                .collect();
            let indices = pauru_core::fulfillment::groups(
                ids,
                serde_json::from_value(allowed).map_err(|_| BAD)?,
            );
            let groups: Vec<_> = indices.iter().map(|&i| &choices[i]).collect();
            panels.push(json!({"panel_id":id,"name":name,"groups":groups,"min_price_per_gb":gb,"min_price_per_day":day}));
        }
        config["summary"] = summary;
        config["panels"] = json!(panels);
        out["partner"] = config;
    }
    Ok(out)
}
