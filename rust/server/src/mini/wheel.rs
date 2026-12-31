use super::*;
use pauru_server::{queue, wallet};
type Tx<'a> = Transaction<'a, Postgres>;
const INVALID: Fail = Fail(409, "wheel_prizes_invalid");

fn draw(bound: u64) -> Result<u64> {
    if bound == 0 {
        return Err(INVALID);
    }
    let end = u64::MAX - u64::MAX % bound;
    loop {
        let mut bytes = [0; 8];
        getrandom::getrandom(&mut bytes).map_err(|_| DOWN)?;
        let n = u64::from_ne_bytes(bytes);
        if n < end {
            return Ok(n % bound);
        }
    }
}
fn prizes(cfg: &Value) -> Value {
    cfg.get("wheel_prizes").cloned().unwrap_or_else(|| {
        json!([
        {"label":"5,000","kind":"wallet","value":5000,"weight":30},
        {"label":"10%","kind":"discount","value":10,"weight":20},
        {"label":"20,000","kind":"wallet","value":20000,"weight":5},
        {"label":"-","kind":"nothing","value":0,"weight":45}])
    })
}
fn pick(raw: &Value) -> Result<(usize, Value)> {
    let list = raw
        .as_array()
        .filter(|v| (2..=12).contains(&v.len()))
        .ok_or(INVALID)?;
    let mut clean = Vec::new();
    let (mut total, mut respins) = (0, 0);
    for p in list {
        let kind = p["kind"].as_str().ok_or(INVALID)?;
        let value = p["value"].as_i64().ok_or(INVALID)?;
        let weight = p["weight"]
            .as_i64()
            .filter(|n| (0..=1000).contains(n))
            .ok_or(INVALID)?;
        let label: String = p["label"]
            .as_str()
            .ok_or(INVALID)?
            .trim()
            .chars()
            .take(64)
            .collect();
        let range = match kind {
            "wallet" | "nothing" => 0..=i64::MAX,
            "points" => 1..=1000000,
            "days" => 1..=3650,
            "volume" | "service" => 1..=10000,
            "discount" => 1..=100,
            "respin" => 1..=50,
            _ => return Err(INVALID),
        };
        if !range.contains(&value) || label.is_empty() {
            return Err(INVALID);
        }
        total += weight;
        if kind == "respin" {
            respins += weight * value;
        }
        clean.push((
            total,
            json!({"label":label,"kind":kind,"weight":weight,"value":value}),
        ));
    }
    if respins >= total {
        return Err(INVALID);
    }
    let n = draw(total as u64)? as i64;
    clean
        .into_iter()
        .enumerate()
        .find_map(|(i, (end, p))| (end > n).then_some((i, p)))
        .ok_or(INVALID)
}
async fn state(tx: &mut Tx<'_>, shop: i64, user: i64, cfg: &Value) -> Result<Value> {
    let style = cfg["wheel_style"].as_str().unwrap_or("wheel");
    let hours = cfg["wheel_every_hours"]
        .as_i64()
        .filter(|h| *h > 0)
        .unwrap_or(24);
    let mut data:Value=sqlx::query_scalar("SELECT jsonb_build_object('bonus',c.bonus_spins,
    'reseller',EXISTS(SELECT FROM reseller_profiles WHERE shop_id=$1 AND customer_id=$2 AND is_active AND (expires_at IS NULL OR expires_at>now())),
    'bought',EXISTS(SELECT FROM orders WHERE shop_id=$1 AND customer_id=$2 AND amount>0 AND status='completed'),
    'last',(SELECT jsonb_build_object('label',label,'kind',kind,'value',value,'at',created_at) FROM wheel_spins WHERE shop_id=$1 AND customer_id=$2 ORDER BY id DESC LIMIT 1),
    'run_at',due,'wait',due>statement_timestamp()) FROM customers c LEFT JOIN LATERAL
    (SELECT created_at+$3::bigint*interval '1 hour' due FROM wheel_spins WHERE shop_id=$1 AND customer_id=$2 AND NOT bonus ORDER BY id DESC LIMIT 1) w ON true
    WHERE c.shop_id=$1 AND c.id=$2").bind(shop).bind(user).bind(hours).fetch_one(&mut **tx).await?;
    crate::timestamps::row(&mut data);
    crate::timestamps::row(&mut data["last"]);
    let bonus = if style == "wheel" {
        data["bonus"].as_i64().unwrap_or(0)
    } else {
        0
    };
    let minimum = cfg["wheel_min_balance"].as_i64().unwrap_or(0);
    let buyers = cfg["wheel_buyers_only"] != false;
    let enabled = cfg["wheel_enabled"] == true;
    let reason = if !enabled {
        None
    } else if data["reseller"] == true && cfg["wheel_resellers_enabled"] != true {
        Some("wheel_off")
    } else if bonus > 0 {
        None
    } else if minimum > 0 && wallet::balance(tx, shop, user).await.map_err(|_| DOWN)? < minimum {
        Some("wheel_balance_low")
    } else if buyers
        && data["bought"] != true
        && !(cfg["first_wheel_free"] == true && data["last"].is_null())
    {
        Some("wheel_buyers_only")
    } else if data["wait"] == true {
        Some("wheel_wait")
    } else {
        None
    };
    Ok(
        json!({"enabled":enabled,"style":style,"buyers_only":buyers,"min_balance":minimum,"cooldown_hours":hours,
    "can_spin":enabled&&reason.is_none(),"reason":reason,"next_spin_at":if bonus>0{Value::Null}else{data["run_at"].clone()},
    "bonus_spins":bonus,"prizes":if style=="wheel"{prizes(cfg)}else{json!([])},
    "dice_prize_amount":if matches!(style,"dice"|"slot"){cfg["wheel_dice_prize"].as_i64().unwrap_or(10000)}else{0},"last_spin":data["last"]}),
    )
}
pub(super) async fn run(tx: &mut Tx<'_>, shop: i64, user: i64, spin: bool) -> Result<Value> {
    if spin {
        sqlx::query(
            "SELECT id FROM customers WHERE shop_id=$1 AND id=$2 AND NOT is_banned FOR UPDATE",
        )
        .bind(shop)
        .bind(user)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(Fail(409, "wheel_off"))?;
    }
    let cfg:Value=sqlx::query_scalar("SELECT coalesce(jsonb_object_agg(key,value),'{}'::jsonb) FROM shop_settings WHERE shop_id=$1 AND (key LIKE 'wheel_%' OR key IN ('first_wheel_free','club_tiers','loyalty_enabled','loyalty_tiers'))").bind(shop).fetch_one(&mut **tx).await?;
    let info = state(tx, shop, user, &cfg).await?;
    if !spin {
        return Ok(info);
    }
    if info["can_spin"] != true {
        return Err(Fail(
            409,
            match info["reason"].as_str() {
                Some("wheel_wait") => "wheel_wait",
                Some("wheel_buyers_only") => "wheel_buyers_only",
                Some("wheel_balance_low") => "wheel_balance_low",
                _ => "wheel_off",
            },
        ));
    }
    let style = info["style"].as_str().ok_or(DOWN)?;
    let panel = cfg["wheel_service_panel"].as_i64();
    let (index, mut prize, rolled) = if matches!(style, "dice" | "slot") {
        let dice = style == "dice";
        let n = draw(if dice { 6 } else { 64 })? as i64 + 1;
        let amount = if pauru_core::operations::dice_wins(style, n) {
            info["dice_prize_amount"].as_i64().unwrap_or(0)
        } else {
            0
        };
        (
            0,
            json!({"label":format!("{} {n}",if dice{"🎲"}else{"🎰"}),"kind":if amount>0{"wallet"}else{"nothing"},"value":amount,"weight":1}),
            Some(n),
        )
    } else {
        let (i, p) = pick(&info["prizes"])?;
        if info["prizes"]
            .as_array()
            .ok_or(INVALID)?
            .iter()
            .any(|v| v["kind"] == "service" && v["weight"] != 0)
        {
            sqlx::query("SELECT id FROM panels WHERE id=$1 AND shop_id=$2 AND is_active AND NOT national_mode FOR SHARE").bind(panel).bind(shop).fetch_optional(&mut **tx).await?.ok_or(INVALID)?;
        }
        (i, p, None)
    };
    let bonus = info["bonus_spins"].as_i64().unwrap_or(0);
    let mut value = prize["value"].as_i64().ok_or(INVALID)?;
    if rolled.is_none() {
        let mut left = (bonus - 1).max(0);
        if prize["kind"] == "respin" {
            value = value.min(50 - left);
            left += value;
            prize["value"] = json!(value);
        }
        sqlx::query("UPDATE customers SET bonus_spins=$3 WHERE shop_id=$1 AND id=$2")
            .bind(shop)
            .bind(user)
            .bind(left)
            .execute(&mut **tx)
            .await?;
    }
    let kind = prize["kind"].as_str().ok_or(INVALID)?;
    let id:i64=sqlx::query_scalar("INSERT INTO wheel_spins(shop_id,customer_id,label,kind,value,bonus,created_at) VALUES($1,$2,$3,$4,$5,$6,statement_timestamp()) RETURNING id::bigint")
        .bind(shop).bind(user).bind(prize["label"].as_str()).bind(kind).bind(value).bind(bonus>0).fetch_one(&mut **tx).await?;
    let mut code = None;
    match kind {
        "wallet" if value > 0 => {
            wallet::apply(
                tx,
                shop,
                user,
                value,
                wallet::Operation::Reward {
                    key: &format!("wheel:{id}"),
                    separate: false,
                    memo: Some(if rolled.is_some() {
                        "lucky dice"
                    } else {
                        "lucky wheel"
                    }),
                },
            )
            .await
            .map_err(|_| DOWN)?;
        }
        "discount" => {
            let token = format!("W{id}{:04X}", draw(65536)?);
            sqlx::query("INSERT INTO discount_codes(shop_id,customer_id,code,kind,value,max_uses,per_customer_limit,expires_at,note,min_amount,used_count,plan_ids,account_plan_ids,first_purchase_only,sticky,is_active,created_at)
            VALUES($1,$2,$3,'percent',$4,1,1,now()+interval '7 days',$5,0,0,'[]','[]',false,false,true,now())").bind(shop).bind(user).bind(&token).bind(value).bind(format!("lucky wheel for customer {user}")).execute(&mut **tx).await?;
            sqlx::query("UPDATE wheel_spins SET code=$2 WHERE id=$1")
                .bind(id)
                .bind(&token)
                .execute(&mut **tx)
                .await?;
            code = Some(token);
        }
        "volume" | "days" => {
            if let Some(hours) = cfg["wheel_claim_hours"].as_i64().filter(|h| *h > 0) {
                sqlx::query("UPDATE wheel_spins SET delivery=json_build_object('deadline',floor(extract(epoch FROM created_at))::bigint+$2::bigint*3600) WHERE id=$1").bind(id).bind(hours).execute(&mut **tx).await?;
            }
        }
        "points" => points(tx, shop, user, id, value, &cfg).await?,
        "service" => {
            let days = cfg["wheel_service_days"]
                .as_i64()
                .filter(|v| *v > 0)
                .unwrap_or(30);
            let params = json!({"wheel_spin":id,"label":"wheel","custom":{"gb":value,"days":days},"panel_id":panel});
            let order:i64=sqlx::query_scalar("INSERT INTO orders(shop_id,customer_id,kind,params,status,source,amount,base_price,reseller_discount,code_discount,paid_at,created_at,updated_at)
            VALUES($1,$2,'purchase',$3,'paid','wheel',0,0,0,0,now(),now(),now()) RETURNING id::bigint").bind(shop).bind(user).bind(params).fetch_one(&mut **tx).await?;
            sqlx::query("UPDATE wheel_spins SET delivery=$2 WHERE id=$1")
                .bind(id)
                .bind(json!({"order_id":order,"days":days}))
                .execute(&mut **tx)
                .await?;
            queue::enqueue(
                tx,
                queue::Job {
                    shop: Some(shop),
                    queue: "provision",
                    kind: "order",
                    payload: &json!({"order_id":order}),
                    dedupe: Some(&format!("order:{order}:provision")),
                    maximum: 8,
                    delay_seconds: 0.,
                },
                None,
            )
            .await?
            .ok_or(DOWN)?;
        }
        _ => {}
    }
    let next = state(tx, shop, user, &cfg).await?;
    let balance = wallet::balance(tx, shop, user).await.map_err(|_| DOWN)?;
    Ok(
        json!({"index":index,"prize":prize,"code":code,"rolled":rolled,"won":kind!="nothing","spin_id":if rolled.is_some(){0}else{id},"balance":balance,"next_spin_at":next["next_spin_at"],"bonus_spins":next["bonus_spins"]}),
    )
}
async fn points(
    tx: &mut Tx<'_>,
    shop: i64,
    user: i64,
    id: i64,
    value: i64,
    cfg: &Value,
) -> Result<()> {
    let (score,fa,reseller):(i64,bool,bool)=sqlx::query_as("UPDATE customers SET club_points=club_points+$3 WHERE shop_id=$1 AND id=$2 RETURNING club_points::bigint,coalesce(locale,'fa')='fa',EXISTS(SELECT FROM reseller_profiles WHERE shop_id=$1 AND customer_id=$2 AND is_active AND (expires_at IS NULL OR expires_at>now()))")
        .bind(shop).bind(user).bind(value).fetch_one(&mut **tx).await?;
    sqlx::query("INSERT INTO club_entries(shop_id,customer_id,delta,balance,event,reason,created_at) VALUES($1,$2,$3,$4,$5,$6,now())").bind(shop).bind(user).bind(value).bind(score).bind(format!("wheel:{id}")).bind(if fa{"گردونه"}else{"Wheel"}).execute(&mut **tx).await?;
    if !reseller && cfg["club_tiers"] == true && cfg["loyalty_enabled"] == true {
        let tiers = cfg["loyalty_tiers"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let percent = tiers
            .iter()
            .filter(|t| t["min_spent"].as_i64().unwrap_or(0) <= score)
            .max_by_key(|t| t["min_spent"].as_i64().unwrap_or(0))
            .and_then(|t| t["percent"].as_i64())
            .unwrap_or(0);
        sqlx::query("UPDATE customers SET tier_percent=$3,total_spent=(SELECT coalesce(sum(amount),0) FROM orders WHERE customer_id=$2 AND status='completed' AND kind IN ('purchase','renew','extra_volume','extra_days','upgrade')) WHERE shop_id=$1 AND id=$2").bind(shop).bind(user).bind(percent).execute(&mut **tx).await?;
    }
    Ok(())
}
