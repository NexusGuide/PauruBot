use super::*;
use crate::management::panel_access;

#[derive(serde::Deserialize)]
struct Plan {
    title: String,
    panel_id: Option<i64>,
    data_gb: i64,
    days: i64,
    price: i64,
    #[serde(default)]
    group_ids: Vec<String>,
    is_active: Option<bool>,
    renewable: Option<bool>,
}

pub(super) async fn save(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    staff: i64,
    id: Option<i64>,
    body: Bytes,
) -> Result<Value> {
    let plan: Plan = serde_json::from_slice(&body).map_err(|_| BAD)?;
    let title = plan.title.trim();
    if title.is_empty()
        || plan.title.chars().count() > 96
        || !(0..=100000).contains(&plan.data_gb)
        || !(0..=3650).contains(&plan.days)
        || !(0..=100_000_000_000).contains(&plan.price)
        || plan.group_ids.len() > 50
    {
        return Err(BAD);
    }
    shop::allow(tx, shop, "manual_plans").await?;
    // Serialize the per-shop quota check with creation.
    sqlx::query("SELECT id FROM shops WHERE id=$1 FOR UPDATE")
        .bind(shop)
        .fetch_one(&mut **tx)
        .await?;
    let sort = if let Some(key) = id {
        sqlx::query_scalar::<_, i64>(
            "SELECT sort::bigint FROM plans WHERE shop_id=$1 AND id=$2 FOR UPDATE",
        )
        .bind(shop)
        .bind(key)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(Fail(404, "not_found"))?
    } else {
        let n = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM plans WHERE shop_id=$1")
            .bind(shop)
            .fetch_one(&mut **tx)
            .await?;
        if n >= 50 {
            return Err(Fail(422, "own_too_many_plans"));
        }
        n
    };
    let mut groups: Vec<String> = plan
        .group_ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    let cfg:Option<Value>=sqlx::query_scalar("SELECT to_jsonb(c) FROM partner_bot_configs c JOIN shops s ON s.id=c.shop_id AND s.parent_id=c.parent_shop_id WHERE c.shop_id=$1 FOR SHARE OF c").bind(shop).fetch_optional(&mut **tx).await?;
    let partner = cfg.is_some();
    const MISSING: Fail = Fail(409, "own_panel_unreachable");
    let (panel, owner) = if let Some(c) = cfg {
        let rows:Vec<Value>=sqlx::query_scalar("SELECT to_jsonb(b) FROM partner_panel_bindings b WHERE b.shop_id=$1 AND is_active ORDER BY id FOR SHARE").bind(shop).fetch_all(&mut **tx).await?;
        if rows.is_empty() {
            return Err(Fail(409, "partner_no_panels_bound"));
        }
        let b = rows
            .iter()
            .find(|r| {
                plan.panel_id.is_none()
                    || [r["child_panel_id"].as_i64(), r["parent_panel_id"].as_i64()]
                        .contains(&plan.panel_id)
            })
            .ok_or(Fail(422, "partner_panel_not_allowed"))?;
        let rate = |key: &str| {
            b[format!("{key}_override")]
                .as_i64()
                .or_else(|| c[key].as_i64())
                .unwrap_or_default()
        };
        let floor = pauru_core::partners::floor(
            (
                plan.data_gb,
                rate("min_price_per_gb"),
                c["allow_unlimited_gb"] == true,
                c["min_unlimited_gb_price"].as_i64().unwrap_or_default(),
            ),
            (
                plan.days,
                rate("min_price_per_day"),
                c["allow_unlimited_days"] == true,
                c["min_unlimited_days_price"].as_i64().unwrap_or_default(),
            ),
        );
        match floor {
            Err(error) => return Ok(json!({"detail":{"error":error}})),
            Ok(f) if f > i128::from(plan.price) => {
                return Ok(
                    json!({"detail":{"error":"partner_price_below_floor","price":plan.price,"floor":i64::try_from(f).unwrap_or(i64::MAX)}}),
                );
            }
            _ => (),
        }
        let allowed: Vec<String> =
            serde_json::from_value(b["allowed_group_ids"].clone()).map_err(|_| BAD)?;
        let allowed: Vec<_> = allowed
            .iter()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        if groups.is_empty() {
            groups = allowed
        } else if !allowed.is_empty() {
            let disallowed: Vec<_> = groups.iter().filter(|g| !allowed.contains(g)).collect();
            if !disallowed.is_empty() {
                return Ok(
                    json!({"detail":{"error":"partner_group_not_allowed","disallowed":disallowed}}),
                );
            }
        }
        let (key, owner) = match b["child_panel_id"].as_i64() {
            Some(key) => (key, shop),
            None => (
                b["parent_panel_id"].as_i64().ok_or(MISSING)?,
                c["parent_shop_id"].as_i64().ok_or(MISSING)?,
            ),
        };
        sqlx::query("SELECT id FROM panels WHERE id=$1 AND shop_id=$2 FOR SHARE")
            .bind(key)
            .bind(owner)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(MISSING)?;
        (key, owner)
    } else {
        groups.sort();
        groups.dedup();
        (
            sqlx::query_scalar::<_, i64>(
                "SELECT id::bigint FROM panels WHERE shop_id=$1 ORDER BY id LIMIT 1 FOR SHARE",
            )
            .bind(shop)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(MISSING)?,
            shop,
        )
    };
    let invalid = Fail(422, "own_group_not_allowed");
    let opts = if groups.is_empty() {
        json!({})
    } else {
        match panel_access::groups_for(tx, owner, Some(panel)).await? {
            None if !partner => return Err(Fail(422, "own_panel_unreachable")),
            Some(rows) if groups.iter().any(|g| !rows.iter().any(|r| r["id"] == *g)) => {
                return Err(invalid);
            }
            _ => (),
        }
        if groups.iter().all(|g| g.bytes().all(|b| b.is_ascii_digit())) {
            let ids = groups
                .iter()
                .map(|g| g.parse::<i64>())
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|_| invalid)?;
            json!({"group_ids":ids})
        } else if partner {
            json!({"inbounds":groups})
        } else {
            return Err(invalid);
        }
    };
    let active = plan.is_active.unwrap_or(true);
    let renewable = plan.renewable.unwrap_or(true);
    let (key, action) = if let Some(key) = id {
        sqlx::query("UPDATE plans SET panel_id=$2,title=$3,data_gb=$4,days=$5,price=$6,panel_options=$7,is_active=$8,renewable=$9,delivery=CASE WHEN $11 THEN delivery ELSE 'panel' END,updated_at=now() WHERE shop_id=$1 AND id=$10")
        .bind(shop).bind(panel).bind(title).bind(plan.data_gb).bind(plan.days).bind(plan.price).bind(&opts).bind(active).bind(renewable).bind(key).bind(partner).execute(&mut **tx).await?;
        (key, "own.plan.update")
    } else {
        let key:i64=sqlx::query_scalar("INSERT INTO plans(shop_id,panel_id,title,data_gb,days,price,panel_options,is_active,renewable,sort,description,ip_limit,audience,button_style,delivery,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,'',0,'all','{}','panel',now(),now()) RETURNING id::bigint")
        .bind(shop).bind(panel).bind(title).bind(plan.data_gb).bind(plan.days).bind(plan.price).bind(&opts).bind(active).bind(renewable).bind(sort).fetch_one(&mut **tx).await?;
        (key, "own.plan.create")
    };
    let ids: Vec<_> = opts["group_ids"]
        .as_array()
        .into_iter()
        .flatten()
        .map(Value::to_string)
        .collect();
    let item = json!({"id":key,"panel_id":panel,"title":title,"data_gb":plan.data_gb,"days":plan.days,"price":plan.price,"group_ids":ids,"is_active":active,"renewable":renewable,"sold":0});
    sqlx::query("INSERT INTO audit_log(shop_id,actor_type,actor_id,action,entity,entity_id,after,ip,created_at) VALUES($1,'staff',$2,$3,'plan',$4,$5,'telegram-webapp',now())").bind(shop).bind(staff).bind(action).bind(key).bind(&item).execute(&mut **tx).await?;
    Ok(json!({"plan":item}))
}
