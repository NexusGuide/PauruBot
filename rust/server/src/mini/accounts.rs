use super::*;
const MISSING: Fail = Fail(404, "account_not_found");
const URL: &str =
    "coalesce(nullif(h.options->>'dashboard_url',''),rtrim(h.base_url,'/')||'/dashboard/','')";
const FIELDS:&str="a.id,a.username,a.status,a.data_limit,a.used_bytes,a.max_users,a.users_count,a.expire_at,
 p.title AS plan_title,coalesce(p.price,0) AS price,coalesce(p.gb_price,0) AS gb_price,coalesce(p.user_price,0) AS user_price,
 CASE WHEN a.expire_at IS NOT NULL AND p.day_price>0 THEN p.day_price ELSE 0 END AS day_price";
fn packages(p: &Value) -> Option<Vec<Value>> {
    if p["renew_packages_enabled"] != true {
        return None;
    }
    let list = p["renew_packages"].as_array()?;
    if list.len() > 12 {
        return None;
    }
    list.iter()
        .map(|r| {
            let mut v = json!({});
            for (k, max) in [
                ("days", 3650),
                ("gb", 100000),
                ("price", 1_000_000_000_000),
                ("users", 10000),
            ] {
                if k == "users" && r[k].is_null() {
                    continue;
                }
                let n = r[k].as_u64().filter(|n| *n <= max)?;
                if k != "users" || n > 0 {
                    v[k] = json!(n)
                }
            }
            Some(v)
        })
        .collect()
}
fn render(row: &mut Value) -> Value {
    let plan = row["plan"].take();
    let mut item = row["item"].take();
    let mut choices = vec![];
    if plan.is_null() {
        item["renew"] = Value::Null
    } else {
        let packages = packages(&plan).unwrap_or_default();
        let quota = plan["data_gb"].as_i64().unwrap_or(0) > 0;
        let custom = plan["renew_custom_enabled"] == true
            && plan["day_price"].as_i64().unwrap_or(0) > 0
            && (!quota || plan["gb_price"].as_i64().unwrap_or(0) > 0);
        let plain = !custom && packages.is_empty();
        if plan["renewable"] == true {
            if plain {
                choices.push(json!({}))
            }
            choices.extend((0..packages.len()).map(|i| json!({"package":i})));
        }
        item["renew"] = json!({"allowed":plan["renewable"],"plain":plain,"packages":packages,"custom":custom,"quota":quota,"day_price":plan["day_price"],"gb_price":plan["gb_price"]});
    }
    let auto = &row["auto"];
    let choice = auto
        .get("package")
        .map_or_else(|| json!({}), |index| json!({"package":index}));
    item["auto_renew"] = json!({"on":auto.is_object()&&matches!(&auto["stopped"],Value::Null|Value::Bool(false)),"choice":choice,"choices":choices,"stopped":auto["stopped"]});
    crate::timestamps::row(&mut item);
    item
}
fn bounds(plan: &Value, cfg: &Value, unit: &str, cap: i64, default: i64) -> [i64; 2] {
    let read = |field: &str, fallback: i64| {
        let key = format!("{unit}_{field}");
        plan[&key]
            .as_i64()
            .or_else(|| cfg[format!("panel_accounts_{key}")].as_i64())
            .unwrap_or(fallback)
    };
    let min = read("min", 1).clamp(1, cap);
    let max = read("max", default);
    [min, if max == 0 { cap } else { max.clamp(min, cap) }]
}
async fn plans(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    reseller: bool,
    available: bool,
) -> Result<Value> {
    Ok(sqlx::query_scalar("WITH eligible AS (
 SELECT p.id,p.title,p.description,p.category_id,p.data_gb,p.max_users,p.days,p.price,p.gb_price,p.user_price,p.day_price,p.sort
 FROM account_plans p JOIN panels h ON h.id=p.panel_id AND h.shop_id=p.shop_id
 LEFT JOIN categories c ON c.id=p.category_id AND c.shop_id=p.shop_id LEFT JOIN categories parent ON parent.id=c.parent_id AND parent.shop_id=c.shop_id
 WHERE p.shop_id=$1 AND p.is_active AND h.is_active AND h.kind='pasarguard'
 AND (p.category_id IS NULL OR (c.is_active AND (c.parent_id IS NULL OR parent.is_active)))
 AND (p.audience='all' OR (p.audience='resellers')=$2))
 SELECT jsonb_build_object('available',$3::boolean,'plans',coalesce((SELECT jsonb_agg(to_jsonb(e)-'sort' ORDER BY e.sort,e.price,e.id) FROM eligible e),'[]'::jsonb),
 'categories',coalesce((SELECT jsonb_agg(jsonb_build_object('id',c.id,'title',coalesce(parent.title||' › ','')||c.title) ORDER BY c.sort,c.id)
 FROM categories c LEFT JOIN categories parent ON parent.id=c.parent_id AND parent.shop_id=c.shop_id WHERE c.id IN (SELECT category_id FROM eligible)),'[]'::jsonb))")
 .bind(shop).bind(reseller).bind(available).fetch_one(&mut **tx).await?)
}

async fn login(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    account: i64,
) -> Result<Value> {
    use base64::{Engine, engine::general_purpose::URL_SAFE};
    let (username,url,enc):(String,String,String)=sqlx::query_as(&format!("SELECT a.username,{URL},a.password_enc FROM panel_accounts a JOIN panels h ON h.id=a.panel_id AND h.shop_id=a.shop_id WHERE a.shop_id=$1 AND a.customer_id=$2 AND a.id=$3 AND a.status IN ('active','expired','paused')")).bind(shop).bind(id).bind(account).fetch_optional(&mut **tx).await?.ok_or(MISSING)?;
    let master = Zeroizing::new(env::var("MASTER_KEY").map_err(|_| DOWN)?);
    if master.chars().count() < 32 {
        return Err(DOWN);
    }
    let mut key = Zeroizing::new([0u8; 32]);
    hkdf::Hkdf::<sha2::Sha256>::new(Some(b"paurubot/secretbox/v1"), master.as_bytes())
        .expand(b"panel", key.as_mut())
        .map_err(|_| DOWN)?;
    let encoded = Zeroizing::new(URL_SAFE.encode(key.as_slice()));
    let bytes = Zeroizing::new(
        fernet::Fernet::new(&encoded)
            .ok_or(DOWN)?
            .decrypt(&enc)
            .map_err(|_| DOWN)?,
    );
    Ok(
        json!({"username":username,"url":url,"password":std::str::from_utf8(&bytes).map_err(|_|DOWN)?}),
    )
}

pub(super) async fn execute(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    op: Op,
    account: Option<i64>,
    body: Bytes,
) -> Result<Value> {
    if op == Op::AccountLogin {
        return login(tx, shop, id, account.ok_or(BAD)?).await;
    }
    let (cfg,reseller,direct):(Value,bool,bool)=sqlx::query_as("SELECT
 (SELECT coalesce(jsonb_object_agg(key,value),'{}'::jsonb) FROM shop_settings WHERE shop_id=$1 AND key IN ('panel_accounts_enabled','panel_accounts_resellers_only','panel_accounts_gb_min','panel_accounts_gb_max','panel_accounts_days_min','panel_accounts_days_max')),
 EXISTS(SELECT FROM reseller_profiles WHERE customer_id=$2 AND is_active AND (expires_at IS NULL OR expires_at>now())),parent_id IS NULL OR reseller_profile_id IS NULL FROM shops WHERE id=$1")
 .bind(shop).bind(id).fetch_one(&mut **tx).await?;
    let available = direct
        && cfg["panel_accounts_enabled"] == true
        && (reseller || cfg["panel_accounts_resellers_only"] != true);
    if op == Op::AccountPlans {
        return plans(tx, shop, reseller, available).await;
    }
    let lock = if op == Op::AccountAuto {
        " FOR UPDATE OF a"
    } else {
        ""
    };
    let mut rows:Vec<Value>=sqlx::query_scalar(&format!("SELECT jsonb_build_object('item',(SELECT to_jsonb(x) FROM (SELECT {FIELDS},{URL} AS login_url)x),
 'plan',to_jsonb(p),'auto',a.auto_renew) FROM panel_accounts a
 JOIN panels h ON h.id=a.panel_id AND h.shop_id=a.shop_id LEFT JOIN account_plans p ON p.shop_id=a.shop_id AND p.id=a.plan_id
 WHERE a.shop_id=$1 AND a.customer_id=$2 AND ($3::bigint IS NULL OR a.id=$3) AND a.status IN ('active','expired','paused') ORDER BY a.id DESC{lock}"))
 .bind(shop).bind(id).bind(account).fetch_all(&mut **tx).await?;
    if op == Op::Accounts {
        return Ok(
            json!({"available":available,"items":rows.iter_mut().map(render).collect::<Vec<_>>()}),
        );
    }
    let row = rows.first_mut().ok_or(MISSING)?;
    let limits = json!({"gb":bounds(&row["plan"],&cfg,"gb",100000,1000),"days":bounds(&row["plan"],&cfg,"days",3650,365)});
    let mut item = render(row);
    if op == Op::AccountAuto {
        #[derive(serde::Deserialize)]
        struct Choice {
            enabled: bool,
            package: Option<u8>,
        }
        let data: Choice = serde_json::from_slice(&body).map_err(|_| BAD)?;
        if data.package.is_some_and(|n| n > 50) {
            return Err(BAD);
        }
        let choice = if data.enabled {
            let v = data
                .package
                .map_or_else(|| json!({}), |n| json!({"package":n}));
            if !item["auto_renew"]["choices"]
                .as_array()
                .is_some_and(|opts| opts.contains(&v))
            {
                return Err(Fail(400, "renew_option_unavailable"));
            }
            Some(v)
        } else {
            None
        };
        sqlx::query("UPDATE panel_accounts SET auto_renew=$4,updated_at=now() WHERE shop_id=$1 AND customer_id=$2 AND id=$3").bind(shop).bind(id).bind(account.ok_or(BAD)?).bind(&choice).execute(&mut **tx).await?;
        item["auto_renew"]["choice"] = choice.unwrap_or_else(|| json!({}));
        item["auto_renew"]["on"] = json!(data.enabled);
        item["auto_renew"]["stopped"] = Value::Null;
        return Ok(json!({"account":item}));
    }
    Ok(json!({"account":item,"limits":limits}))
}
