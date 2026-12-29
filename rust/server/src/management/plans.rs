//! Service and account plans. Only the fixed writable columns below may be
//! changed. Archiving retains order history and the national fallback mapping.
use super::*;
use serde::{Deserialize, Serialize};

const SERVICE: &str = "title,description,category_id,location_id,panel_id,price,days,data_gb,ip_limit,audience,renewable,sort,is_active,button_style,on_hold,panel_options,username_prefix,addons,delivery,renew_mode";
const ACCOUNT: &str = "panel_id,category_id,title,description,role_id,data_gb,max_users,days,price,gb_price,user_price,day_price,gb_min,gb_max,days_min,days_max,renew_packages_enabled,renew_packages,renew_custom_enabled,renew_mode,renewable,audience,discounts_allowed,reseller_discount,sort,is_active";

#[derive(Deserialize, Serialize)]
struct Common {
    title: String,
    description: Option<String>,
    category_id: Option<i64>,
    panel_id: Option<i64>,
    price: i64,
    #[serde(default = "all")]
    audience: String,
    #[serde(default = "yes")]
    renewable: bool,
    #[serde(default)]
    sort: i32,
    #[serde(default = "yes")]
    is_active: bool,
    renew_mode: Option<String>,
}
fn all() -> String {
    "all".into()
}
fn yes() -> bool {
    true
}
fn panel() -> String {
    "panel".into()
}
fn month() -> i32 {
    30
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Options {
    group_ids: Vec<i64>,
    inbounds: Vec<String>,
    service_ids: Vec<i64>,
    squad_ids: Vec<String>,
    template_id: Option<i64>,
    inbound_id: Option<i64>,
    flow: Option<String>,
    limit_ip: Option<u8>,
    profile: Option<String>,
    group: Option<String>,
}
#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Style {
    emoji: String,
    badge: String,
    style: String,
    emoji_id: String,
}

#[derive(Deserialize, Serialize)]
struct Addons {
    #[serde(default = "yes")]
    extras: bool,
    extra_gb_price: Option<u64>,
    extra_day_price: Option<u64>,
}
impl Default for Addons {
    fn default() -> Self {
        Self {
            extras: true,
            extra_gb_price: None,
            extra_day_price: None,
        }
    }
}
#[derive(Deserialize, Serialize)]
struct ServicePlan {
    #[serde(flatten)]
    base: Common,
    location_id: Option<i64>,
    days: i32,
    data_gb: i32,
    #[serde(default)]
    ip_limit: u8,
    #[serde(default)]
    on_hold: bool,
    username_prefix: Option<String>,
    #[serde(default)]
    panel_options: Options,
    #[serde(default)]
    addons: Addons,
    #[serde(default)]
    button_style: Style,
    #[serde(default = "panel")]
    delivery: String,
}
#[derive(Deserialize, Serialize)]
struct Package {
    days: u32,
    gb: u32,
    price: u64,
    #[serde(skip_serializing_if = "zero")]
    users: Option<u32>,
}
fn zero(v: &Option<u32>) -> bool {
    v.unwrap_or_default() == 0
}
#[derive(Deserialize, Serialize)]
struct AccountPlan {
    #[serde(flatten)]
    base: Common,
    role_id: i32,
    #[serde(default)]
    data_gb: i32,
    max_users: Option<i32>,
    #[serde(default = "month")]
    days: i32,
    #[serde(default)]
    gb_price: u64,
    #[serde(default)]
    user_price: u64,
    #[serde(default)]
    day_price: u64,
    gb_min: Option<i32>,
    gb_max: Option<i32>,
    days_min: Option<i32>,
    days_max: Option<i32>,
    #[serde(default)]
    renew_packages_enabled: bool,
    #[serde(default)]
    renew_packages: Vec<Package>,
    #[serde(default)]
    renew_custom_enabled: bool,
    #[serde(default)]
    discounts_allowed: bool,
    #[serde(default)]
    reseller_discount: bool,
}

fn check(ok: bool, field: &'static str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(Failure::Invalid(vec![field]))
    }
}
impl Common {
    fn validate(&self, account: bool, days: i32, gb: i32) -> Result<()> {
        check((1..=96).contains(&self.title.chars().count()), "title")?;
        check(
            self.description
                .as_ref()
                .is_none_or(|s| s.chars().count() <= if account { 2000 } else { 1000 }),
            "description",
        )?;
        check(
            (0..=if account {
                1_000_000_000_000
            } else {
                100_000_000_000
            })
                .contains(&self.price),
            "price",
        )?;
        check((0..=3650).contains(&days), "days")?;
        check((0..=100_000).contains(&gb), "data_gb")?;
        check(
            matches!(self.audience.as_str(), "all" | "customers" | "resellers"),
            "audience",
        )?;
        check(
            matches!(
                self.renew_mode.as_deref(),
                None | Some("extend_reset" | "extend_carry" | "restart_reset" | "restart_carry")
            ),
            "renew_mode",
        )
    }
}
fn service_values(body: &Value) -> Result<Value> {
    let mut data: ServicePlan =
        serde_json::from_value(body.clone()).map_err(|_| Failure::Invalid(vec![]))?;
    data.base.validate(false, data.days, data.data_gb)?;
    check(data.ip_limit <= 100, "ip_limit")?;
    check(
        matches!(data.delivery.as_str(), "stock" | "panel"),
        "delivery",
    )?;
    data.username_prefix = data.username_prefix.filter(|s| !s.is_empty());
    check(
        data.username_prefix.as_ref().is_none_or(|s| {
            s.len() <= 16
                && s.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        }),
        "username_prefix",
    )?;
    let o = &data.panel_options;
    check(
        [
            o.group_ids.len(),
            o.service_ids.len(),
            o.inbounds.len(),
            o.squad_ids.len(),
        ]
        .iter()
        .all(|n| *n <= 50)
            && o.template_id.is_none_or(|n| n > 0)
            && o.inbound_id.is_none_or(|n| n > 0)
            && o.limit_ip.is_none_or(|n| n <= 100)
            && o.flow.as_ref().is_none_or(|s| {
                s.len() <= 40
                    && s.bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            })
            && [&o.group, &o.profile].into_iter().flatten().all(|s| {
                s.chars().count() <= 64
                    && !s.contains(['/', '?', '#'])
                    && !s.chars().any(|c| c < ' ')
            })
            && o.group.as_ref().is_none_or(|s| !s.contains('&')),
        "panel_options",
    )?;
    let b = &data.button_style;
    check(
        b.emoji.chars().count() <= 8
            && matches!(b.badge.as_str(), "" | "hot" | "new" | "best" | "sale")
            && matches!(b.style.as_str(), "" | "primary" | "success" | "danger")
            && b.emoji_id.len() <= 25
            && b.emoji_id.bytes().all(|c| c.is_ascii_digit()),
        "button_style",
    )?;
    check(
        [data.addons.extra_gb_price, data.addons.extra_day_price]
            .into_iter()
            .flatten()
            .all(|n| n <= 1_000_000_000),
        "addons",
    )?;
    let mut out = json!(data);
    for key in ["addons", "button_style", "panel_options"] {
        if let Some(obj) = out[key].as_object_mut() {
            obj.retain(|_, v| !v.is_null() && v != "" && !v.as_array().is_some_and(Vec::is_empty));
        }
    }
    Ok(out)
}

fn account_values(body: &Value) -> Result<Value> {
    let data: AccountPlan =
        serde_json::from_value(body.clone()).map_err(|_| Failure::Invalid(vec![]))?;
    data.base.validate(true, data.days, data.data_gb)?;
    check(data.base.panel_id.is_some(), "panel_id")?;
    check(data.role_id > 0, "role_id")?;
    check(
        data.max_users.is_none_or(|n| (1..=10_000).contains(&n)),
        "max_users",
    )?;
    for (price, key) in [
        (data.gb_price, "gb_price"),
        (data.day_price, "day_price"),
        (data.user_price, "user_price"),
    ] {
        check(price <= 10_000_000_000, key)?;
    }
    for (lo, hi, max, key) in [
        (data.gb_min, data.gb_max, 100_000, "gb_min"),
        (data.days_min, data.days_max, 3650, "days_min"),
    ] {
        check(
            lo.unwrap_or(1) >= 1
                && hi.unwrap_or(max) <= max
                && lo.unwrap_or(1) <= hi.unwrap_or(max),
            key,
        )?;
    }
    check(
        data.renew_packages.len() <= 12
            && data.renew_packages.iter().all(|p| {
                p.days <= 3650
                    && p.gb <= 100_000
                    && p.price <= 1_000_000_000_000
                    && p.users.unwrap_or(0) <= 10_000
            }),
        "renew_packages",
    )?;
    Ok(json!(data))
}

async fn references(c: &mut Context<'_>, v: &Value, account: bool) -> Result<()> {
    let (valid_category, valid_location, kind): (bool, bool, Option<String>) = sqlx::query_as(
        "SELECT ($2::bigint IS NULL OR EXISTS(SELECT FROM categories WHERE shop_id=$1 AND id=$2)),
 ($3::bigint IS NULL OR EXISTS(SELECT FROM locations WHERE shop_id=$1 AND id=$3)),
 (SELECT kind::text FROM panels WHERE shop_id=$1 AND id=$4)",
    )
    .bind(c.shop)
    .bind(v["category_id"].as_i64())
    .bind(v["location_id"].as_i64())
    .bind(v["panel_id"].as_i64())
    .fetch_one(&mut *c.db)
    .await?;
    if !valid_category || !valid_location || (!v["panel_id"].is_null() && kind.is_none()) {
        return Err(Failure::NotFound);
    }
    if account && kind.as_deref() != Some("pasarguard") {
        return Err(Failure::Rule("account_panel_not_pasarguard"));
    }
    if v["location_id"].is_null() {
        if v["delivery"] == "stock" {
            return Err(Failure::Rule("stock_plan_needs_location"));
        }
        if kind.is_none() {
            return Err(Failure::Rule("plan_needs_panel_or_location"));
        }
    }
    Ok(())
}

pub(super) async fn execute(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let account = matches!(r.op, SaveAccountPlan | ArchiveAccountPlan);
    let (entity, table, fields) = if account {
        ("account_plan", "account_plans", ACCOUNT)
    } else {
        ("plan", "plans", SERVICE)
    };
    let before = if let Some(id) = r.id {
        let sql =
            format!("SELECT to_jsonb(p) FROM {table} p WHERE shop_id=$1 AND id=$2 FOR UPDATE");
        let mut old: Value = sqlx::query_scalar(&sql)
            .bind(c.shop)
            .bind(id)
            .fetch_optional(&mut *c.db)
            .await?
            .ok_or(Failure::NotFound)?;
        timestamps::row(&mut old);
        Some(old)
    } else {
        None
    };
    let (mut row, action): (Value, &str) = if matches!(r.op, ArchivePlan | ArchiveAccountPlan) {
        let sql = format!(
            "UPDATE {table} p SET is_active=false,updated_at=now() WHERE shop_id=$1 AND id=$2 RETURNING to_jsonb(p)"
        );
        (
            sqlx::query_scalar(&sql)
                .bind(c.shop)
                .bind(r.id)
                .fetch_one(&mut *c.db)
                .await?,
            "archive",
        )
    } else {
        let mut values = if r.op == ClonePlan {
            let mut data = before.clone().ok_or(Failure::NotFound)?;
            data["title"] = json!(
                format!("{} (2)", data["title"].as_str().unwrap_or_default())
                    .chars()
                    .take(96)
                    .collect::<String>()
            );
            data["is_active"] = json!(false);
            data
        } else if account {
            account_values(r.body)?
        } else {
            service_values(r.body)?
        };
        references(c, &values, account).await?;
        // Parameterized values and fixed column lists prevent writing shop_id, id or system fields.
        let (sql, action) = if r.op != ClonePlan && r.id.is_some() {
            (
                format!(
                    "UPDATE {table} p SET ({fields})=(SELECT {fields} FROM jsonb_populate_record(NULL::{table},$2::jsonb)),updated_at=now() WHERE p.shop_id=$1 AND p.id=$3 RETURNING to_jsonb(p)"
                ),
                "update",
            )
        } else {
            let (fields, action) = if r.op == ClonePlan {
                (format!("{fields},national_stock_plan_id"), "clone")
            } else {
                (fields.to_string(), "create")
            };
            (
                format!(
                    "INSERT INTO {table} AS p (shop_id,{fields},created_at,updated_at) SELECT $1,{fields},now(),now() FROM jsonb_populate_record(NULL::{table},$2::jsonb) RETURNING to_jsonb(p)"
                ),
                action,
            )
        };
        if let Some(obj) = values.as_object_mut() {
            obj.remove("id");
        }
        let mut q = sqlx::query_scalar(&sql).bind(c.shop).bind(values);
        if action == "update" {
            q = q.bind(r.id)
        }
        (q.fetch_one(&mut *c.db).await?, action)
    };
    timestamps::row(&mut row);
    let id = row["id"].as_i64().ok_or(Failure::Unavailable)?;
    let after = match action {
        "archive" => None,
        "clone" => Some(json!({"from":r.id})),
        _ => Some(row.clone()),
    };
    c.audit(
        &format!("{entity}.{action}"),
        entity,
        Some(id),
        if action == "update" { before } else { None },
        after,
    )
    .await?;
    let mut out = json!({"id":id});
    for key in fields.split(',') {
        out[key] = row[key].take();
    }
    Ok(out)
}

#[test]
fn compact_preserves_zero_and_false() {
    let out=service_values(&json!({"title":"کالا","price":0,"days":0,"data_gb":1,"addons":{"extras":false,"extra_gb_price":0},"panel_options":{"limit_ip":0,"inbounds":[]},"shop_id":91})).unwrap_or_else(|_|panic!("valid service plan rejected"));
    assert_eq!(out["addons"], json!({"extras":false,"extra_gb_price":0}));
    assert_eq!(out["panel_options"], json!({"limit_ip":0}));
    assert!(out.get("shop_id").is_none());
}
#[test]
fn package_limits_and_ranges() {
    let mut form = json!({"panel_id":1,"role_id":2,"title":"demo","price":0,"renew_packages":[{"days":1,"gb":0,"price":0,"users":0}]});
    assert_eq!(
        account_values(&form).unwrap_or_else(|_| panic!("valid account plan rejected"))["renew_packages"],
        json!([{"days":1,"gb":0,"price":0}])
    );
    form["gb_max"] = json!(4);
    form["gb_min"] = json!(5);
    assert!(account_values(&form).is_err());
}
