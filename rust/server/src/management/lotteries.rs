//! All draw side effects share the management transaction and lottery row lock.
use super::*;
use pauru_server::{queue, wallet};
use serde::Deserialize;
use sqlx::Acquire;

const SCORES: &str = include_str!("lottery_scores.sql");
const FIELDS: &str = "id,title,prize,prize_amount,winners,mode,pick,points_per,board,prizes,starts_at,ends_at,status,result";
const INVALID: Failure = Failure::Rule("lottery_prizes_invalid");
const NAME: &str =
    "coalesce(nullif(trim(first_name),''),'@'||nullif(username,''),telegram_id::text)";

#[derive(Default, Deserialize)]
#[serde(default)]
struct Prize {
    kind: String,
    value: i64,
    days: i64,
    panel_id: i64,
    label: String,
}
fn clean(raw: &Value) -> Result<Vec<Value>> {
    let prizes: Vec<Prize> = serde_json::from_value(raw.clone()).map_err(|_| INVALID)?;
    if prizes.len() > 20 {
        return Err(INVALID);
    }
    prizes
        .into_iter()
        .map(|p| {
            if p.label.chars().count() > 64
                || p.label.contains('\0')
                || !(0..=3650).contains(&p.days)
                || p.panel_id < 0
                || !(0..=10_000_000_000).contains(&p.value)
            {
                return Err(INVALID);
            }
            let label = p.label.trim();
            let mut item = json!({"kind":p.kind,"value":p.value,"label":label});
            match p.kind.as_str() {
                "service" if p.days > 0 && p.panel_id > 0 && (1..=10000).contains(&p.value) => {
                    item["days"] = json!(p.days);
                    item["panel_id"] = json!(p.panel_id);
                }
                "wallet" if p.value > 0 => {}
                "text" if !label.is_empty() => item["value"] = json!(0),
                _ => return Err(INVALID),
            }
            Ok(item)
        })
        .collect()
}
pub(crate) fn prizes(row: &Value) -> Vec<Value> {
    if row["prizes"].as_array().is_some_and(|a| !a.is_empty()) {
        return clean(&row["prizes"]).unwrap_or_default();
    }
    let amount = row["prize_amount"].as_i64().unwrap_or_default();
    let label: String = row["prize"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(64)
        .collect();
    if label.is_empty() && amount == 0 {
        return vec![];
    }
    vec![
        json!({"kind":if amount>0{"wallet"}else{"text"},"value":amount,"label":label});
        row["winners"].as_u64().unwrap_or(1).clamp(1, 100) as usize
    ]
}
async fn validate(c: &mut Context<'_>, raw: &Value) -> Result<Vec<Value>> {
    let items = clean(raw)?;
    let ids: Vec<i64> = items
        .iter()
        .filter_map(|p| p["panel_id"].as_i64())
        .collect();
    if !ids.is_empty() && !sqlx::query_scalar::<_,bool>("SELECT NOT EXISTS(SELECT FROM unnest($2::bigint[]) i WHERE NOT EXISTS(SELECT FROM panels WHERE id=i AND shop_id=$1 AND is_active AND NOT national_mode))").bind(c.shop).bind(ids).fetch_one(&mut *c.db).await?{return Err(Failure::Rule("lottery_prize_panel"))}
    Ok(items)
}
#[derive(Deserialize)]
struct Body {
    title: String,
    #[serde(default)]
    prize: String,
    #[serde(default)]
    prize_amount: i64,
    winners: Option<i32>,
    mode: Option<String>,
    pick: Option<String>,
    board: Option<String>,
    #[serde(default)]
    points_per: i32,
    starts_at: Option<String>,
    ends_at: String,
}
async fn create(c: &mut Context<'_>, body: &Value) -> Result<Value> {
    let b: Body =
        serde_json::from_value(body.clone()).map_err(|_| Failure::Invalid(vec!["lottery"]))?;
    let mode = b.mode.as_deref().unwrap_or("join");
    let pick = b.pick.as_deref().unwrap_or("random");
    let board = b.board.as_deref().unwrap_or("none");
    let winners = b.winners.unwrap_or(1);
    if !(1..=96).contains(&b.title.chars().count())
        || b.prize.chars().count() > 255
        || b.title.contains('\0')
        || b.prize.contains('\0')
        || !(0..=10_000_000_000).contains(&b.prize_amount)
        || !(1..=100).contains(&winners)
        || !(0..=1_000_000_000).contains(&b.points_per)
        || !matches!(mode, "join" | "purchases" | "points")
        || !matches!(board, "none" | "self" | "top")
        || !matches!(pick, "top" | "random")
    {
        return Err(Failure::Invalid(vec!["lottery"]));
    }
    for s in [b.starts_at.as_ref(), Some(&b.ends_at)]
        .into_iter()
        .flatten()
    {
        if !(10..=48).contains(&s.len())
            || !s
                .bytes()
                .all(|v| v.is_ascii_digit() || b"TtZz:.-+ ".contains(&v))
            || !sqlx::query_scalar::<_, bool>("SELECT pg_input_is_valid($1,'timestamptz')")
                .bind(s)
                .fetch_one(&mut *c.db)
                .await?
        {
            return Err(Failure::Rule("lottery_dates_invalid"));
        }
    }
    let items = validate(c, body.get("prizes").unwrap_or(&json!([]))).await?;
    if items.is_empty() && b.prize.trim().is_empty() {
        return Err(INVALID);
    }
    if mode == "points" && b.points_per == 0 {
        return Err(Failure::Rule("lottery_points_per_invalid"));
    }
    let count = if items.is_empty() {
        winners
    } else {
        items.len() as i32
    };
    let id:i64=sqlx::query_scalar("INSERT INTO lotteries(shop_id,title,prize,prize_amount,winners,mode,pick,board,points_per,prizes,starts_at,ends_at,status,result,created_at)
 SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9,$10,coalesce($11::text::timestamptz,now()),$12::text::timestamptz,'open','{}',now()
 WHERE $12::text::timestamptz>greatest(now(),$11::text::timestamptz) RETURNING id")
 .bind(c.shop).bind(b.title).bind(b.prize).bind(b.prize_amount).bind(count).bind(mode).bind(pick).bind(board).bind(if mode=="points"{b.points_per}else{0}).bind(json!(items)).bind(b.starts_at).bind(b.ends_at).fetch_optional(&mut *c.db).await?.ok_or(Failure::Rule("lottery_dates_invalid"))?;
    let row = read(c, id, false).await?;
    c.audit(
        "lottery.create",
        "lottery",
        Some(id),
        None,
        Some(row.clone()),
    )
    .await?;
    Ok(row)
}
async fn read(c: &mut Context<'_>, id: i64, lock: bool) -> Result<Value> {
    let clause = if lock { " FOR UPDATE" } else { "" };
    let mut row:Value=sqlx::query_scalar(&format!("SELECT to_jsonb(l) FROM (SELECT {FIELDS} FROM lotteries WHERE shop_id=$1 AND id=$2{clause}) l")).bind(c.shop).bind(id).fetch_optional(&mut *c.db).await.map_err(|err|{
 // A concurrent draw or edit can invalidate a REPEATABLE READ snapshot.
 if lock && err.as_database_error().and_then(|e|e.code()).as_deref()==Some("40001"){
 Failure::Conflict("lottery_changed")
 }else{Failure::from(err)}
 })?.ok_or(Failure::NotFound)?;
    timestamps::row(&mut row);
    Ok(row)
}
async fn standings(c: &mut Context<'_>, id: i64, r: Request<'_>, contacts: bool) -> Result<Value> {
    let sql=format!("{SCORES}, page AS (SELECT customer_id,points,purchases,spent,row_number() OVER (ORDER BY points DESC,reached,customer_id) rank FROM eligible ORDER BY rank LIMIT $3 OFFSET $4)
 SELECT jsonb_build_object('total',(SELECT count(*) FROM eligible),'items',coalesce(jsonb_agg(to_jsonb(p)||jsonb_build_object('name',{NAME},'username',CASE WHEN $5 THEN username END,'telegram_id',CASE WHEN $5 THEN telegram_id END,'phone',CASE WHEN $5 THEN phone END) ORDER BY rank),'[]')) FROM page p JOIN customers ON id=p.customer_id AND shop_id=$1");
    Ok(sqlx::query_scalar(&sql)
        .bind(c.shop)
        .bind(id)
        .bind(r.limit)
        .bind(r.offset)
        .bind(contacts)
        .fetch_one(&mut *c.db)
        .await?)
}
async fn list(c: &mut Context<'_>, contacts: bool) -> Result<Value> {
    let panels:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',id,'name',name) FROM panels WHERE shop_id=$1 AND is_active AND NOT national_mode ORDER BY id").bind(c.shop).fetch_all(&mut *c.db).await?;
    let mut rows:Vec<Value>=sqlx::query_scalar(&format!("SELECT to_jsonb(l) FROM (SELECT {FIELDS} FROM lotteries WHERE shop_id=$1 ORDER BY id DESC LIMIT 50) l ORDER BY l.id DESC")).bind(c.shop).fetch_all(&mut *c.db).await?;
    for row in &mut rows {
        timestamps::row(row);
        row["prizes"] = json!(prizes(row));
        let result = row["result"].clone();
        let (entrants, tickets): (i64, i64) = if row["status"] == "drawn" {
            (
                result["entrants"].as_i64().unwrap_or_default(),
                result["tickets"].as_i64().unwrap_or_default(),
            )
        } else {
            sqlx::query_as(&format!(
                "{SCORES} SELECT count(*),coalesce(sum(points),0)::bigint FROM eligible"
            ))
            .bind(c.shop)
            .bind(row["id"].as_i64())
            .fetch_one(&mut *c.db)
            .await?
        };
        row["entrants"] = json!(entrants);
        row["tickets"] = json!(tickets);
        let mut awards=result["awards"].as_array().cloned().unwrap_or_else(||result["winners"].as_array().into_iter().flatten().enumerate().map(|(i,id)|json!({"rank":i+1,"customer_id":id,"points":0,"purchases":0,"spent":0,"kind":"text","label":row["prize"],"value":0,"status":"manual"})).collect());
        let mut names = vec![];
        if !awards.is_empty() {
            let sql=format!("SELECT jsonb_build_object('name',coalesce({NAME},'#'||(a->>'customer_id')),'username',CASE WHEN $3 THEN username END,'telegram_id',CASE WHEN $3 THEN telegram_id END,'phone',CASE WHEN $3 THEN phone END,'state',o.status,'service',s.panel_username)
 FROM jsonb_array_elements($2) WITH ORDINALITY AS x(a,n)
 LEFT JOIN customers c ON c.shop_id=$1 AND c.id=(a->>'customer_id')::bigint
 LEFT JOIN orders o ON o.shop_id=$1 AND o.customer_id=c.id AND o.id=(a->>'order_id')::bigint
 LEFT JOIN services s ON s.id=o.service_id AND s.shop_id=$1 AND s.customer_id=c.id ORDER BY n");
            let info: Vec<Value> = sqlx::query_scalar(&sql)
                .bind(c.shop)
                .bind(json!(awards))
                .bind(contacts)
                .fetch_all(&mut *c.db)
                .await?;
            for (award, data) in awards.iter_mut().zip(info) {
                for k in ["name", "username", "telegram_id", "phone"] {
                    award[k] = data[k].clone()
                }
                names.push(json!({"id":award["customer_id"],"name":data["name"]}));
                if award["kind"] == "service" && award["order_id"].is_number() {
                    match data["state"].as_str() {
                        Some("completed") => {
                            award["status"] = json!("applied");
                            award["service"] = json!(data["service"].as_str().unwrap_or_default())
                        }
                        None | Some("failed" | "canceled" | "refunded") => {
                            award["status"] = json!("failed")
                        }
                        _ => {}
                    }
                }
            }
        }
        row["awards"] = json!(awards);
        row["winner_names"] = json!(names);
    }
    Ok(json!({"panels":panels,"items":rows}))
}

type Score = (i64, i64, i64, i64);
fn weighted(pool: &[Score], total: u64) -> Result<usize> {
    // Reject the incomplete interval so each ticket has the same chance.
    let cutoff = total.wrapping_neg() % total;
    let mut bytes = [0; 8];
    let mut ticket = loop {
        getrandom::getrandom(&mut bytes).map_err(|_| Failure::Unavailable)?;
        let n = u64::from_le_bytes(bytes);
        if n >= cutoff {
            break n % total;
        }
    };
    for (i, row) in pool.iter().enumerate() {
        if ticket < row.1 as u64 {
            return Ok(i);
        }
        ticket -= row.1 as u64;
    }
    Err(Failure::Unavailable)
}
async fn enqueue(
    c: &mut Context<'_>,
    queue: &str,
    kind: &str,
    payload: Value,
    key: String,
) -> Result<()> {
    queue::enqueue(
        c.db,
        queue::Job {
            shop: Some(c.shop),
            queue,
            kind,
            payload: &payload,
            dedupe: Some(&key),
            maximum: 8,
            delay_seconds: 0.,
        },
        c.cid,
    )
    .await?;
    Ok(())
}
async fn draw(c: &mut Context<'_>, id: i64, row: &Value) -> Result<()> {
    let prizes = prizes(row);
    if prizes.is_empty() {
        return Err(INVALID);
    }
    let mut pool:Vec<Score>=sqlx::query_as(&format!("{SCORES} SELECT customer_id,points,purchases,spent FROM eligible ORDER BY points DESC,reached,customer_id")).bind(c.shop).bind(id).fetch_all(&mut *c.db).await?;
    let entrants = pool.len();
    let tickets = pool
        .iter()
        .try_fold(0u64, |sum, s| sum.checked_add(s.1 as u64))
        .ok_or(Failure::Unavailable)?;
    let mut left = tickets;
    let mut awards = vec![];
    let mut winners = vec![];
    let top = row["pick"] == "top";
    if top {
        pool.reverse()
    }
    for (i, mut award) in prizes.into_iter().enumerate() {
        if pool.is_empty() {
            break;
        }
        let index = if top {
            pool.len() - 1
        } else {
            weighted(&pool, left)?
        };
        let (customer, points, purchases, spent) = pool.swap_remove(index);
        left -= points as u64;
        let rank = i + 1;
        winners.push(customer);
        award["rank"] = json!(rank);
        award["customer_id"] = json!(customer);
        award["points"] = json!(points);
        award["purchases"] = json!(purchases);
        award["spent"] = json!(spent);
        match award["kind"].as_str() {
            Some("wallet") => {
                let mut tx = c.db.begin().await?;
                let memo = format!("lottery {}", row["title"].as_str().unwrap_or_default());
                let posted = wallet::apply(
                    &mut tx,
                    c.shop,
                    customer,
                    award["value"].as_i64().ok_or(INVALID)?,
                    wallet::Operation::Reward {
                        key: &format!("lottery:{id}:{customer}"),
                        separate: false,
                        memo: Some(&memo),
                    },
                )
                .await
                .map_err(|_| Failure::Unavailable)?;
                if !posted.is_some_and(|p| p.created) {
                    return Err(Failure::Conflict("lottery_closed"));
                }
                tx.commit().await?;
                award["status"] = json!("paid");
            }
            Some("service") => {
                let params = json!({"lottery":{"id":id,"rank":rank},"label":"lottery","custom":{"gb":award["value"],"days":award["days"]},"panel_id":award["panel_id"]});
                let order:Option<i64>=sqlx::query_scalar("INSERT INTO orders(shop_id,customer_id,kind,status,params,base_price,reseller_discount,code_discount,amount,paid_at,source,created_at,updated_at)
 SELECT $1,$2,'purchase','paid',$3,0,0,0,0,now(),'lottery',now(),now() FROM panels WHERE shop_id=$1 AND id=$4 AND is_active AND NOT national_mode RETURNING id")
 .bind(c.shop).bind(customer).bind(params).bind(award["panel_id"].as_i64()).fetch_optional(&mut *c.db).await?;
                if let Some(order) = order {
                    enqueue(
                        c,
                        "provision",
                        "order",
                        json!({"order_id":order}),
                        format!("order:{order}:provision"),
                    )
                    .await?;
                    award["order_id"] = json!(order);
                    award["status"] = json!("queued")
                } else {
                    award["status"] = json!("failed")
                }
            }
            _ => award["status"] = json!("manual"),
        }
        awards.push(award);
    }
    let result = json!({"winners":winners,"entrants":entrants,"tickets":tickets,"awards":awards});
    sqlx::query("UPDATE lotteries SET status='drawn',result=$3::jsonb||jsonb_build_object('at',now()) WHERE shop_id=$1 AND id=$2").bind(c.shop).bind(id).bind(result).execute(&mut *c.db).await?;
    enqueue(
        c,
        "notify",
        "lottery_result",
        json!({"lottery_id":id}),
        format!("lottery:{id}:result"),
    )
    .await
}
pub(super) async fn execute(c: &mut Context<'_>, r: Request<'_>, contacts: bool) -> Result<Value> {
    if r.op == Lotteries {
        return list(c, contacts).await;
    }
    if r.op == CreateLottery {
        return create(c, r.body).await;
    }
    let id = r.id.ok_or(Failure::NotFound)?;
    let row = read(c, id, r.op != Standings).await?;
    if r.op == Standings {
        return standings(c, id, r, contacts).await;
    }
    if row["status"] != "open" {
        return Err(Failure::Conflict("lottery_closed"));
    }
    if r.op == LotteryPrizes {
        let items = validate(c, &r.body["prizes"]).await?;
        if items.is_empty() {
            return Err(INVALID);
        }
        sqlx::query("UPDATE lotteries SET prizes=$3,winners=$4,prize='',prize_amount=0 WHERE shop_id=$1 AND id=$2").bind(c.shop).bind(id).bind(json!(items)).bind(items.len() as i32).execute(&mut *c.db).await?;
        c.audit(
            "lottery.prizes",
            "lottery",
            Some(id),
            Some(json!({"prizes":row["prizes"]})),
            Some(json!({"prizes":items})),
        )
        .await?;
    } else {
        let action = match r.set_id {
            Some("cancel") => {
                sqlx::query("UPDATE lotteries SET status='canceled' WHERE shop_id=$1 AND id=$2")
                    .bind(c.shop)
                    .bind(id)
                    .execute(&mut *c.db)
                    .await?;
                "lottery.cancel"
            }
            Some("draw") => {
                draw(c, id, &row).await?;
                "lottery.draw"
            }
            _ => return Err(Failure::NotFound),
        };
        c.audit(action, "lottery", Some(id), None, None).await?;
    }
    read(c, id, false).await
}
