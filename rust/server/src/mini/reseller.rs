use super::*;
use sqlx::PgConnection;
pub(crate) async fn desk(
    db: &mut PgConnection,
    shop: i64,
    id: i64,
    days: i32,
    plans: bool,
) -> std::result::Result<Value, sqlx::Error> {
    let catalog = catalog::desk_plans(db, shop, id).await?;
    let mut expiring=sqlx::query_scalar::<_,Value>("SELECT jsonb_build_object('id',s.id,'label',s.label,'panel_username',s.panel_username,'status',s.status,
 'expire_at',s.expire_at,'used_bytes',s.used_bytes,'data_limit',s.data_limit,
 'days_left',CASE WHEN s.expire_at IS NOT NULL THEN greatest(0,floor(extract(epoch FROM (s.expire_at-now()))/86400)::int) END,
 'plan_id',s.plan_id,'panel_id',s.panel_id,'can_renew',p.national_mode OR p.kind<>'ibsng')
 FROM services s JOIN panels p ON p.shop_id=s.shop_id AND p.id=s.panel_id
 WHERE s.shop_id=$1 AND s.customer_id=$2 AND NOT s.is_trial AND s.status IN ('active','on_hold','limited','expired')
 AND (s.expire_at<=now()+make_interval(days=>$3) OR (s.data_limit>0 AND s.used_bytes::numeric*10>=s.data_limit::numeric*9))
 ORDER BY s.expire_at NULLS LAST,s.id LIMIT 50").bind(shop).bind(id).bind(days).fetch_all(&mut *db).await?;
    let mut figures=sqlx::query_scalar::<_,Value>("WITH scope AS (
 SELECT (SELECT id FROM shops WHERE reseller_profile_id=r.id AND parent_id=r.shop_id ORDER BY id LIMIT 1) AS bot
 FROM reseller_profiles r WHERE r.shop_id=$1 AND r.customer_id=$2 AND r.is_active AND (r.expires_at IS NULL OR r.expires_at>now()))
 SELECT jsonb_build_object('active',(SELECT count(*) FROM services s WHERE ((s.shop_id=$1 AND s.customer_id=$2) OR s.shop_id=scope.bot) AND status='active'),
 'month_orders',o.n,'month_amount',o.amount) FROM scope CROSS JOIN LATERAL
 (SELECT count(*) AS n,coalesce(sum(amount),0) AS amount FROM orders
 WHERE ((shop_id=$1 AND customer_id=$2) OR shop_id=scope.bot) AND status='completed' AND completed_at>=now()-interval '30 days') o")
 .bind(shop).bind(id).fetch_one(&mut *db).await?;
    figures["expiring"] = json!(expiring.len());
    if plans {
        let balance=sqlx::query_scalar::<_,i64>("SELECT balance FROM ledger_accounts WHERE shop_id=$1 AND customer_id=$2 AND kind='wallet'").bind(shop).bind(id).fetch_optional(&mut *db).await?.unwrap_or_default();
        let entries=catalog.iter().map(|plan|json!({"id":plan["id"],"title":plan["title"],"data_gb":plan["data_gb"],"days":plan["days"],"price":plan["price"],"base_price":plan["base_price"]})).collect::<Vec<_>>();
        return Ok(json!({"balance":balance,"figures":figures,"plans":entries}));
    }
    let by_id = catalog
        .iter()
        .filter_map(|p| Some((p["id"].as_i64()?, p)))
        .collect::<HashMap<_, _>>();
    for row in &mut expiring {
        let bytes = row["data_limit"].as_i64().unwrap_or_default();
        let used = row["used_bytes"].as_i64().unwrap_or_default();
        row["gb_left"] = json!((bytes > 0).then(|| {
            ((bytes.saturating_sub(used).max(0) as f64 / 1073741824.) * 10.).round_ties_even() / 10.
        }));
        let plan = row["plan_id"]
            .as_i64()
            .and_then(|v| by_id.get(&v))
            .filter(|p| {
                row["can_renew"] == true
                    && p["renewable"] == true
                    && (p["panel_id"].is_null() || p["panel_id"] == row["panel_id"])
            });
        row["renew_price"] = plan.map_or(Value::Null, |p| p["price"].clone());
        for key in ["plan_id", "panel_id", "can_renew"] {
            row.as_object_mut().unwrap().remove(key);
        }
        crate::timestamps::row(row);
    }
    Ok(json!({"figures":figures,"expiring":expiring}))
}

pub(super) async fn view(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    query: &HashMap<String, String>,
) -> Result<Value> {
    let days = query
        .get("days")
        .map_or(Some(3), |v| v.parse::<i32>().ok())
        .filter(|n| (1..=60).contains(n))
        .ok_or(Fail(422, "invalid_request"))?;
    match desk(tx, shop, id, days, false).await {
        Ok(v) => Ok(v),
        Err(sqlx::Error::RowNotFound) => Err(Fail(403, "not_reseller")),
        Err(e) => Err(e.into()),
    }
}
