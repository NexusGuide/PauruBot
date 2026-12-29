//! Inventory filters, group actions and national fallback rules.
use super::*;

async fn inventory(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let days = r
        .query
        .get("remaining_days")
        .map(|_| r.number("remaining_days", 0))
        .transpose()?;
    let search = r.query.get("search").map_or("", String::as_str);
    let (limit, offset) = (r.number("limit", 25)?, r.number("offset", 0)?);
    if !(1..=100).contains(&limit)
        || offset < 0
        || days.is_some_and(|n| !(0..=3650).contains(&n))
        || search.chars().count() > 96
        || !matches!(
            r.status,
            None | Some("available" | "reserved" | "sold" | "disabled")
        )
    {
        return Err(Failure::Invalid(vec![]));
    }
    let plan = r.number("plan_id", 0)?;
    let data: Value = sqlx::query_scalar(include_str!("inventory.sql"))
        .bind(c.shop)
        .bind((plan != 0).then_some(plan))
        .bind(r.status)
        .bind(search.trim())
        .bind(days.map(|d| d as i32))
        .bind(limit)
        .bind(offset)
        .bind(STORAGE_LIMIT)
        .fetch_one(&mut *c.db)
        .await?;
    Ok(timestamps::normalize(data))
}
async fn bulk(c: &mut Context<'_>, body: &Value) -> Result<Value> {
    let action = body["action"]
        .as_str()
        .ok_or(Failure::Invalid(vec!["action"]))?;
    let mut ids: Vec<i64> =
        serde_json::from_value(body["ids"].clone()).map_err(|_| Failure::Invalid(vec!["ids"]))?;
    if !(1..=200).contains(&ids.len()) {
        return Err(Failure::Invalid(vec!["ids"]));
    }
    ids.sort_unstable();
    ids.dedup();
    let used:Vec<bool>=sqlx::query_scalar("SELECT status='sold' OR order_id IS NOT NULL FROM stock_items WHERE shop_id=$1 AND id=ANY($2) ORDER BY id FOR UPDATE").bind(c.shop).bind(&ids).fetch_all(&mut *c.db).await?;
    if used.len() != ids.len() {
        return Err(Failure::NotFound);
    }
    if used.contains(&true) {
        return Err(Failure::Conflict("stock_sold"));
    }
    let stmt = match action {
        "delete" => "DELETE FROM stock_items WHERE shop_id=$1 AND id=ANY($2)",
        "enable" => "UPDATE stock_items SET status='available' WHERE shop_id=$1 AND id=ANY($2)",
        "disable" => "UPDATE stock_items SET status='disabled' WHERE shop_id=$1 AND id=ANY($2)",
        _ => return Err(Failure::Invalid(vec!["action"])),
    };
    sqlx::query(stmt)
        .bind(c.shop)
        .bind(&ids)
        .execute(&mut *c.db)
        .await?;
    c.audit(
        &format!("stock.{action}"),
        "stock",
        None,
        None,
        Some(json!({"ids":ids})),
    )
    .await?;
    Ok(json!({"changed":ids.len()}))
}
async fn mapping(c: &mut Context<'_>, id: i64, body: &Value) -> Result<Value> {
    let target = if body["stock_plan_id"].is_null() {
        None
    } else {
        Some(
            body["stock_plan_id"]
                .as_i64()
                .filter(|n| *n > 0)
                .ok_or(Failure::Invalid(vec!["stock_plan_id"]))?,
        )
    };
    let valid=sqlx::query_scalar::<_,bool>("SELECT delivery<>'stock' AND panel_id IS NOT NULL FROM plans WHERE shop_id=$1 AND id=$2 FOR UPDATE").bind(c.shop).bind(id).fetch_optional(&mut *c.db).await?.ok_or(Failure::NotFound)?;
    if !valid {
        return Err(Failure::Rule("national_requires_fixed_panel"));
    }
    if let Some(t) = target
        && !sqlx::query_scalar::<_, bool>(
            "SELECT delivery='stock' AND is_active FROM plans WHERE shop_id=$1 AND id=$2 FOR SHARE",
        )
        .bind(c.shop)
        .bind(t)
        .fetch_optional(&mut *c.db)
        .await?
        .ok_or(Failure::NotFound)?
    {
        return Err(Failure::Rule("plan_unavailable"));
    }
    sqlx::query(
        "UPDATE plans SET national_stock_plan_id=$3,updated_at=now() WHERE shop_id=$1 AND id=$2",
    )
    .bind(c.shop)
    .bind(id)
    .bind(target)
    .execute(&mut *c.db)
    .await?;
    c.audit(
        "national.mapping",
        "plan",
        Some(id),
        None,
        Some(json!({"stock_plan_id":target})),
    )
    .await?;
    Ok(json!({"ok":true}))
}

pub(in crate::management) async fn execute(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    match r.op {
        Inventory => inventory(c, r).await,
        ImportStock => super::import::run(c, r.body).await,
        BulkStock => bulk(c, r.body).await,
        StockMapping => mapping(c, r.id.ok_or(Failure::NotFound)?, r.body).await,
        NationalSwitch => {
            let id = r.id.ok_or(Failure::NotFound)?;
            let enabled = r.body["enabled"]
                .as_bool()
                .ok_or(Failure::Invalid(vec!["enabled"]))?;
            if sqlx::query(
                "UPDATE panels SET national_mode=$3,updated_at=now() WHERE shop_id=$1 AND id=$2",
            )
            .bind(c.shop)
            .bind(id)
            .bind(enabled)
            .execute(&mut *c.db)
            .await?
            .rows_affected()
                == 0
            {
                return Err(Failure::NotFound);
            }
            let out = json!({"enabled":enabled});
            c.audit(
                "national.switch",
                "panel",
                Some(id),
                None,
                Some(out.clone()),
            )
            .await?;
            Ok(out)
        }
        _ => unreachable!(),
    }
}
