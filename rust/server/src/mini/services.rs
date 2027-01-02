use super::*;
mod detail;
pub(super) use detail::{detail, revoke};
const MISSING: Fail = Fail(404, "service_not_found");
const SELECT:&str="SELECT jsonb_build_object('item',(
 SELECT to_jsonb(x) FROM (SELECT s.id,coalesce(s.alerts_sent::jsonb->'_volume_muted_by'=to_jsonb(s.customer_id),false) AS volume_muted,
 coalesce(nullif(s.label,''),s.panel_username) AS label,s.panel_username AS username,s.status,s.is_trial,s.data_limit,s.used_bytes,
 s.expire_at,s.created_at,nullif(p.days,0) AS plan_days,s.limited_at,s.subscription_url,l.title AS location,
 h.location_id,s.plan_id,s.panel_id)x),
 'access',jsonb_build_object('online_at',s.online_at,'client',s.sub_client,'client_at',s.sub_fetched_at),
 'kind',h.kind,'national',h.national_mode,'sub_token',s.sub_token,'addons',p.addons,
 'sell_gb',h.options->'sell_extra_volume','sell_days',h.options->'sell_extra_days',
 'password',CASE WHEN h.kind IN ('mikrotik','ibsng') AND NOT h.national_mode THEN s.panel_data->>'password' END)
 FROM services s JOIN panels h ON h.id=s.panel_id LEFT JOIN plans p ON p.id=s.plan_id
 LEFT JOIN locations l ON l.id=h.location_id AND l.shop_id=h.shop_id
 WHERE s.shop_id=$1 AND s.customer_id=$2";
struct Settings {
    cfg: Value,
    parent: Value,
    local: Value,
    root: bool,
    base: String,
}
impl Settings {
    async fn load(tx: &mut Transaction<'_, Postgres>, shop: i64) -> Result<Self> {
        let (cfg,parent,root,domain):(Value,Option<Value>,bool,Option<String>)=sqlx::query_as("SELECT
 (SELECT coalesce(jsonb_object_agg(key,value),'{}'::jsonb) FROM shop_settings WHERE shop_id=$1 AND key IN ('extras_enabled','extra_gb_price','extra_day_price','extra_gb_min','extra_gb_max','extra_day_min','extra_day_max','move_price','move_enabled','self_delete_refund_percent','self_delete_require_approval','self_delete_enabled','branded_sub_links','location_show_prefix','location_prefixes','child_bot_features')),
 (SELECT value FROM shop_settings WHERE shop_id=s.parent_id AND key='child_bot_default_features'),parent_id IS NULL,
 (SELECT host FROM shop_domains WHERE shop_id=$1 AND for_links AND status='ok' ORDER BY id LIMIT 1)
 FROM shops s WHERE s.id=$1").bind(shop).fetch_one(&mut **tx).await?;
        let local = cfg["child_bot_features"].clone();
        let base = domain.map(|d| format!("https://{d}")).unwrap_or_else(|| {
            env::var("PUBLIC_URL")
                .unwrap_or_default()
                .trim_end_matches('/')
                .to_owned()
        });
        Ok(Self {
            cfg,
            parent: parent.unwrap_or_default(),
            root,
            local,
            base,
        })
    }
    fn allowed(&self, key: &str, default: bool) -> bool {
        self.root
            || self.local[key]
                .as_bool()
                .or_else(|| self.parent[key].as_bool())
                .unwrap_or(default)
    }
    fn choices(&self, unit: &str, cap: i64, options: Vec<i64>) -> Vec<i64> {
        let get = |key: &str| {
            self.cfg[format!("extra_{unit}_{key}")]
                .as_i64()
                .unwrap_or_default()
        };
        pauru_core::operations::extra_choices(get("min"), get("max"), cap, options)
    }
    fn extras(&self, row: &Value) -> Value {
        if row["item"]["is_trial"] == true
            || row["national"] == true
            || !self.allowed("extras", true)
            || self.cfg["extras_enabled"] == false
            || row["addons"]["extras"] == false
            || matches!(row["kind"].as_str(), Some("ibsng" | "mikrotik"))
        {
            return Value::Null;
        }
        let price = |key: &str, fallback: i64| {
            let raw = &row["addons"][key];
            raw.as_i64()
                .or_else(|| raw.as_str()?.parse().ok())
                .or_else(|| self.cfg[key].as_i64())
                .unwrap_or(fallback)
        };
        let gb = (row["sell_gb"] != false).then(|| price("extra_gb_price", 3000));
        let days = (row["sell_days"] != false).then(|| price("extra_day_price", 2000));
        if gb.is_none() && days.is_none() {
            return Value::Null;
        }
        json!({"gb_price":gb,"day_price":days,"gb_choices":self.choices("gb",10000,vec![5,10,20,50,100]),"day_choices":self.choices("day",3650,vec![7,15,30,60,90])})
    }
    fn view(&self, mut row: Value) -> Value {
        let extras = self.extras(&row);
        let mut item = row["item"].take();
        let mut access = row["access"].take();
        let kind = row["kind"].as_str().unwrap_or_default();
        let national = row["national"] == true;
        access["devices"] = json!(matches!(kind, "xui" | "rebecca"));
        crate::timestamps::row(&mut access);
        item["access"] = access;
        item["extras"] = extras;
        if let Some(title) = item["location"].as_str() {
            item["location"] = json!(preferences::display(title, &self.cfg))
        }
        item["changes"] = if national {
            json!(["renew"])
        } else {
            match kind {
                "ibsng" => json!([]),
                "sui" => json!(["renew", "upgrade"]),
                _ => json!(["renew", "revoke", "upgrade"]),
            }
        };
        let mut actions = vec![];
        if self.allowed("self_delete", false) && self.cfg["self_delete_enabled"] == true {
            actions.push("cancel")
        }
        if self.allowed("service_move", false)
            && self.cfg["move_enabled"] != false
            && item["is_trial"] != true
            && matches!(item["status"].as_str(), Some("active" | "on_hold"))
        {
            actions.push("move")
        }
        item["actions"] = json!(actions);
        crate::timestamps::row(&mut item);
        if national {
            item["national_mode"] = json!(true);
            item["subscription_url"] = Value::Null;
            item["download_url"] = Value::Null;
            item["delivery"] = json!("stock");
            return item;
        }
        let branded = row["sub_token"]
            .as_str()
            .filter(|s| !s.is_empty() && !self.base.is_empty())
            .map(|s| format!("{}/s/{s}", self.base));
        item["sub_formats"] = json!([]);
        match kind {
            "mikrotik" | "ibsng" => {
                item["delivery"] = json!("account");
                item["subscription_url"] = Value::Null;
                item["account"] = json!({"username":item["username"],"password":row["password"].as_str().filter(|s|!s.is_empty())})
            }
            "wgdashboard" => {
                item["delivery"] = json!("wireguard");
                item["subscription_url"] = Value::Null;
                item["download_url"] = json!(branded.map(|s| format!("{s}?download=1")))
            }
            _ => {
                item["delivery"] = json!("subscription");
                if let Some(url) = branded {
                    if self.allowed("branded_links", true) && self.cfg["branded_sub_links"] != false
                    {
                        item["subscription_url"] = json!(url)
                    }
                    if item["subscription_url"] == url
                        && matches!(kind, "pasarguard" | "marzban" | "marzneshin" | "rebecca")
                    {
                        item["sub_formats"] = json!(
                            ["v2ray", "clash", "clash-meta", "sing-box", "xray-json"].map(
                                |fmt| json!({"format":fmt,"url":format!("{url}?format={fmt}")})
                            )
                        );
                    }
                }
            }
        }
        item
    }
}
pub(super) async fn list(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    q: &HashMap<String, String>,
) -> Result<Value> {
    let int = |k: &str, min: i64, max: i64| {
        q.get(k)
            .map(|s| {
                s.parse::<i64>()
                    .ok()
                    .filter(|n| (min..=max).contains(n))
                    .ok_or(BAD)
            })
            .transpose()
    };
    let before = int("before", 1, i64::MAX)?;
    let group = int("group", 0, i32::MAX.into())?;
    let search = q.get("q").map(String::as_str);
    if search.is_some_and(|s| s.chars().count() > 120) {
        return Err(BAD);
    }
    let status = q.get("status").map(String::as_str);
    match status {
        None | Some("pending" | "active" | "on_hold" | "limited" | "expired" | "disabled") => (),
        Some("deleted") => return Err(Fail(422, "unsupported_service_status")),
        _ => return Err(BAD),
    }
    let paged = ["limit", "before", "q", "status", "group"]
        .iter()
        .any(|k| q.contains_key(*k));
    let limit = int("limit", 1, 50)?.unwrap_or(20);
    let mut rows:Vec<Value>=sqlx::query_scalar(&format!("{SELECT} AND s.status<>'deleted'
 AND ($3::bigint IS NULL OR s.id<$3) AND ($4::bigint IS NULL OR coalesce(h.location_id,0)=$4)
 AND ($5::text IS NULL OR s.status=$5) AND ($6='' OR strpos(lower(s.label),lower($6))>0 OR strpos(lower(s.panel_username),lower($6))>0)
 ORDER BY s.id DESC LIMIT $7")).bind(shop).bind(id).bind(before).bind(group).bind(status).bind(search.unwrap_or("").trim()).bind(paged.then_some(limit+1)).fetch_all(&mut **tx).await?;
    let next = (paged && rows.len() > limit as usize)
        .then(|| rows[limit as usize - 1]["item"]["id"].clone());
    if paged {
        rows.truncate(limit as usize)
    }
    let settings = Settings::load(tx, shop).await?;
    let mut result = json!({"items":rows.into_iter().map(|r|settings.view(r)).collect::<Vec<_>>()});
    if paged {
        result["next_before"] = json!(next)
    }
    Ok(result)
}
pub(super) async fn change(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    service: i64,
    op: Op,
    body: Bytes,
) -> Result<Value> {
    let data: Value = serde_json::from_slice(&body).map_err(|_| BAD)?;
    let update = if op == Op::Rename {
        let label = data["label"]
            .as_str()
            .filter(|s| (1..=48).contains(&s.chars().count()))
            .ok_or(BAD)?;
        sqlx::query("UPDATE services SET label=$4,updated_at=now() WHERE shop_id=$1 AND customer_id=$2 AND id=$3 AND status<>'deleted'").bind(shop).bind(id).bind(service).bind(label.trim()).execute(&mut **tx).await?
    } else {
        let muted = data["alerts_muted"]
            .as_bool()
            .filter(|_| data.as_object().is_some_and(|o| o.len() == 1))
            .ok_or(BAD)?;
        sqlx::query("UPDATE services SET alerts_sent=CASE WHEN $4 THEN coalesce(alerts_sent::jsonb,'{}'::jsonb)||jsonb_build_object('_volume_muted_by',customer_id) ELSE coalesce(alerts_sent::jsonb,'{}'::jsonb)-'_volume_muted_by' END,updated_at=now() WHERE shop_id=$1 AND customer_id=$2 AND id=$3 AND status<>'deleted'").bind(shop).bind(id).bind(service).bind(muted).execute(&mut **tx).await?
    };
    if update.rows_affected() != 1 {
        return Err(MISSING);
    }
    let row: Value = sqlx::query_scalar(&format!("{SELECT} AND s.status<>'deleted' AND s.id=$3"))
        .bind(shop)
        .bind(id)
        .bind(service)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(MISSING)?;
    let settings = Settings::load(tx, shop).await?;
    Ok(json!({"service":settings.view(row)}))
}

pub(super) async fn options(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    customer: i64,
    id: i64,
    op: Op,
) -> Result<Value> {
    let row: Value = sqlx::query_scalar(&format!("{SELECT} AND s.status<>'deleted' AND s.id=$3"))
        .bind(shop)
        .bind(customer)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(MISSING)?;
    let settings = Settings::load(tx, shop).await?;
    let service = settings.view(row);
    let action = if op == Op::MoveOptions {
        "move"
    } else {
        "cancel"
    };
    if !service["actions"]
        .as_array()
        .is_some_and(|v| v.iter().any(|a| a == action))
    {
        return Err(Fail(
            409,
            if op == Op::MoveOptions {
                "move_unavailable"
            } else {
                "self_delete_off"
            },
        ));
    }
    if op == Op::MoveOptions {
        // Only location availability matters here. Select the actual panel again at checkout.
        let targets=sqlx::query_as::<_,(i64,String,Option<String>)>("SELECT l.id::bigint,l.title,l.flag FROM locations l
 WHERE l.shop_id=$1 AND l.is_active AND l.id IS DISTINCT FROM $2 AND EXISTS (
 SELECT FROM panels p WHERE p.location_id=l.id AND p.shop_id=l.shop_id AND p.is_active AND p.is_healthy IS NOT FALSE AND NOT p.national_mode
 AND coalesce(p.stats#>>'{admin,disabled}','false') NOT IN ('true','1')
 AND (coalesce((p.stats#>>'{admin,max_users}')::numeric,0)=0 OR coalesce((p.stats#>>'{admin,users}')::numeric,0)<(p.stats#>>'{admin,max_users}')::numeric)
 AND (coalesce((p.stats#>>'{admin,data_limit}')::numeric,0)=0 OR coalesce((p.stats#>>'{admin,used_traffic}')::numeric,0)<(p.stats#>>'{admin,data_limit}')::numeric)
 AND (coalesce(p.capacity,0)=0 OR (SELECT count(*) FROM services s WHERE s.panel_id=p.id AND s.status<>'deleted')<p.capacity))
 ORDER BY l.sort,l.id").bind(shop).bind(service["location_id"].as_i64()).fetch_all(&mut **tx).await?;
        let targets=targets.into_iter().map(|(id,title,flag)|json!({"location_id":id,"title":preferences::display(&title,&settings.cfg),"flag":flag})).collect::<Vec<_>>();
        return Ok(
            json!({"price":settings.cfg["move_price"].as_i64().unwrap_or_default(),"targets":targets}),
        );
    }
    let approval = settings.cfg["self_delete_require_approval"] == true;
    let pending=approval&&sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM cancellation_requests WHERE service_id=$1 AND shop_id=$2 AND customer_id=$3 AND status='pending')").bind(id).bind(shop).bind(customer).fetch_one(&mut **tx).await?;
    let percent = settings.cfg["self_delete_refund_percent"]
        .as_i64()
        .unwrap_or(80)
        .clamp(0, 100);
    let mut refund = 0;
    if percent > 0
        && service["is_trial"] != true
        && let Some(paid) = sqlx::query_scalar::<_, Value>(include_str!("refund_quote.sql"))
            .bind(shop)
            .bind(customer)
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?
    {
        let amount = paid["amount"].as_i64().ok_or(BAD)?;
        let net = amount
            .saturating_sub(paid["credited"].as_i64().unwrap_or_default())
            .max(0);
        let seconds = paid["remaining"].as_f64();
        let days = if seconds.is_some() {
            paid["days"].as_i64().unwrap_or_default()
        } else {
            0
        };
        let share = pauru_core::fulfillment::unused(
            seconds.unwrap_or_default(),
            days,
            service["data_limit"].as_i64().unwrap_or_default(),
            service["used_bytes"].as_i64().unwrap_or_default(),
        );
        let value = net as f64 * share * percent as f64 / 100.;
        if value >= 100. {
            refund = ((value / 100.).round_ties_even() as i64).saturating_mul(100);
            if net < amount {
                refund = refund.min(net)
            }
        }
    }
    Ok(json!({"refund":refund,"requires_approval":approval,"pending":pending}))
}

pub(super) async fn devices(
    tx: &mut Transaction<'_, Postgres>,
    redis: &mut MultiplexedConnection,
    shop: i64,
    customer: i64,
    id: i64,
) -> Result<Value> {
    use sqlx::Row;
    const UNAVAILABLE: Fail = Fail(503, "panel_unavailable");
    let row=sqlx::query("SELECT p.kind,p.base_url,p.username,p.password_enc,p.options,p.tls_cert_pem,p.allow_private_address,s.panel_username,coalesce(l.ip_limit,0)::bigint AS ip_limit
    FROM services s JOIN panels p ON p.id=s.panel_id LEFT JOIN plans l ON l.id=s.plan_id WHERE s.id=$1 AND s.shop_id=$2 AND s.customer_id=$3 AND s.status<>'deleted'").bind(id).bind(shop).bind(customer).fetch_optional(&mut **tx).await?.ok_or(MISSING)?;
    if !matches!(row.try_get::<&str, _>("kind")?, "xui" | "rebecca") {
        return Err(Fail(409, "devices_unsupported"));
    }
    if webapp::hit(redis, &format!("rl:devices:{id}"), 60)
        .await
        .map_err(|_| DOWN)?
        > 6
    {
        return Err(Fail(429, "rate_limited"));
    }
    let name: &str = row.try_get("panel_username")?;
    let limit = row.try_get("ip_limit")?;
    tokio::time::timeout(std::time::Duration::from_secs(17), async {
        crate::management::panel_access::connect(&row)
            .await?
            .devices(name, limit)
            .await
            .ok()
    })
    .await
    .ok()
    .flatten()
    .ok_or(UNAVAILABLE)
}
