use super::*;
use pauru_core::{fulfillment::retail, pricing::after_percent, settings::spec};

fn get<'a>(cfg: &'a Value, k: &str) -> &'a Value {
    cfg.get(k)
        .or_else(|| spec(k).map(|s| &s.default))
        .unwrap_or(&Value::Null)
}
fn amount(v: &Value) -> i64 {
    v.as_i64()
        .or_else(|| v.as_str()?.parse().ok())
        .unwrap_or_default()
}
fn ratio(v: &Value) -> Option<(i128, i128)> {
    let repr = v
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string());
    let (whole, frac) = repr.split_once('.').unwrap_or((&repr, ""));
    if frac.len() > 16 || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = format!("{whole}{frac}").parse::<i128>().ok()?;
    Some((n, 10i128.pow(frac.len() as u32)))
}
fn fx(cfg: &Value, plan: &Value, price: i64) -> Option<i64> {
    let rule = &cfg["panel_fx_pricing"][plan["panel_id"].as_i64()?.to_string()];
    let rate = i128::from(amount(&cfg["usdt_rate"]));
    if rule["enabled"] != true || price <= 0 || rate <= 0 {
        return None;
    }
    let (mult, scale) = if rule["multiplier"].is_null() {
        (1, 1)
    } else {
        ratio(&rule["multiplier"])?
    };
    let (mult, scale) = if mult <= 0 { (1, 1) } else { (mult, scale) };
    let usd = if rule["usd_price"].is_null() {
        (0, 1)
    } else {
        ratio(&rule["usd_price"])?
    };
    let (usd, den) = if usd.0 > 0 {
        usd
    } else {
        let base = i128::from(amount(&rule["base_usdt_rate"]));
        if base <= 0 {
            return None;
        }
        ((i128::from(price) * 10000 + base / 2) / base, 10000)
    };
    let step = i128::from(match amount(&rule["round_step"]) {
        0 => 1000,
        n => n.max(1),
    });
    let den = den.checked_mul(scale)?.checked_mul(step)?;
    let raw = usd.checked_mul(rate)?.checked_mul(mult)?;
    i64::try_from((raw.checked_add(den / 2)? / den).checked_mul(step)?).ok()
}
fn percent(price: i64, pct: i64) -> i64 {
    if pct == 0 {
        price
    } else {
        i64::try_from(after_percent(price, pct)).unwrap_or(price)
    }
}
fn quote(profiles: &Value, idx: usize, prices: &Value, price: i64) -> i64 {
    let one = |p: &Value| {
        let fixed =
            |field: &str, tag: &str| prices[format!("{tag}{}", p[field].as_i64()?)].as_i64();
        fixed("rid", "r")
            .or_else(|| fixed("gid", "g"))
            .unwrap_or_else(|| percent(price, amount(&p["pct"])))
    };
    let own = one(&profiles[idx]);
    if profiles[idx + 1].is_null() {
        own
    } else {
        own.max(one(&profiles[idx + 1]))
    }
}
fn price(row: &Value, p: &mut Value) -> Result<()> {
    let cfg = &row["cfg"];
    let profiles = &row["profiles"];
    let id = p["id"].to_string();
    let prices = &row["prices"][&id];
    let original = amount(&p["price"]);
    let mut base = original;
    if !profiles[2].is_null() {
        let fixed = amount(&cfg["resale_prices"][&id]);
        base = retail(
            quote(profiles, 2, prices, original),
            amount(&cfg["resale_markup_percent"]).clamp(0, 500),
            (fixed > 0).then_some(fixed),
        )
        .ok_or(DOWN)?;
    }
    if base == original {
        base = fx(cfg, p, original).unwrap_or(original)
    }
    p["base_price"] = json!(base);
    let categories = cfg["catalog_discount_category_ids"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if profiles[0]["rid"].is_null()
        && row["sale"] == true
        && (categories.is_empty()
            || categories
                .iter()
                .any(|c| Some(amount(c)) == p["category_id"].as_i64()))
    {
        base = percent(base, amount(&cfg["catalog_discount_percent"]).max(0))
    }
    p["price"] = json!(quote(profiles, 0, prices, base));
    Ok(())
}
pub(super) async fn list(tx: &mut Transaction<'_, Postgres>, shop: i64, id: i64) -> Result<Value> {
    let mut row = sqlx::query_scalar::<_, Value>(include_str!("catalog.sql"))
        .bind(shop)
        .bind(id)
        .fetch_one(&mut **tx)
        .await?;
    let mut plans = row["plans"].take();
    for plan in plans.as_array_mut().ok_or(DOWN)? {
        price(&row, plan)?;
        plan.as_object_mut().ok_or(DOWN)?.remove("delivery");
    }
    let mut locations = row["locations"].take();
    let cfg = &row["cfg"];
    for loc in locations.as_array_mut().ok_or(DOWN)? {
        let title = preferences::display(loc["title"].as_str().unwrap_or_default(), cfg);
        loc["title"] = json!(title);
    }
    let mut custom = Value::Null;
    if get(cfg, "custom_buy_enabled") == true
        && (amount(get(cfg, "custom_panel_id")) > 0 || amount(get(cfg, "custom_location_id")) > 0)
    {
        custom = json!({"discount_percent":row["pct"]});
        for field in [
            "min_gb",
            "max_gb",
            "min_days",
            "max_days",
            "gb_price",
            "day_price",
            "base_price",
        ] {
            custom[field] = json!(amount(get(cfg, &format!("custom_{field}"))));
        }
    }
    Ok(json!({"plans":plans,"locations":locations,"categories":row["categories"],"custom":custom}))
}
pub(super) async fn desk_plans(
    db: &mut sqlx::PgConnection,
    shop: i64,
    id: i64,
) -> std::result::Result<Vec<Value>, sqlx::Error> {
    let mut row = sqlx::query_scalar::<_, Value>(include_str!("catalog.sql"))
        .bind(shop)
        .bind(id)
        .fetch_one(db)
        .await?;
    if row["profiles"][0]["rid"].is_null() {
        return Err(sqlx::Error::RowNotFound);
    }
    let mut plans = row["plans"].take();
    let plans = plans.as_array_mut().ok_or(sqlx::Error::RowNotFound)?;
    plans.retain(|p| p["delivery"] != "stock");
    for p in plans.iter_mut() {
        let base = amount(&p["price"]);
        p["base_price"] = json!(base);
        p["price"] = json!(quote(
            &row["profiles"],
            0,
            &row["prices"][p["id"].to_string()],
            base
        ));
    }
    Ok(std::mem::take(plans))
}
#[test]
fn prices() {
    let cfg = json!({"usdt_rate":60000,"panel_fx_pricing":{"1":{"enabled":true,"usd_price":"1.025","multiplier":"1.5"}}});
    assert_eq!(fx(&cfg, &json!({"panel_id":1}), 1000), Some(92000));
    let profiles = json!([{"rid":1,"pct":30},{"rid":2,"gid":3},null,null]);
    assert_eq!(
        quote(&profiles, 0, &json!({"r1":100,"r2":950,"g3":700}), 1000),
        950
    );
}
