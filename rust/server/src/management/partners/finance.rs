use super::*;
use pauru_server::wallet;
use sqlx::Connection;

fn contention(e: sqlx::Error) -> Failure {
    if e.as_database_error().and_then(|e| e.code()).as_deref() == Some("40001") {
        Failure::Conflict("partner_payout_conflict")
    } else {
        Failure::Unavailable
    }
}
async fn summaries(c: &mut Context<'_>, id: Option<i64>) -> Result<HashMap<i64, Value>> {
    Ok(
        sqlx::query_as::<_, (i64, Value)>(include_str!("summary.sql"))
            .bind(c.shop)
            .bind(id)
            .fetch_all(&mut *c.db)
            .await?
            .into_iter()
            .collect(),
    )
}
async fn directory(c: &mut Context<'_>, id: Option<i64>) -> Result<Value> {
    let rows=sqlx::query_as::<_,(i64,Value,String,Option<String>,Value)>("SELECT p.shop_id,to_jsonb(p),s.title,s.bot_username,
 jsonb_build_object('id',u.id,'name',coalesce(nullif(u.first_name,''),nullif(u.username,''),u.telegram_id::text),'username',u.username)
 FROM partner_bot_configs p JOIN shops s ON s.id=p.shop_id AND s.parent_id=p.parent_shop_id
 JOIN customers u ON u.id=p.customer_id AND u.shop_id=p.parent_shop_id
 WHERE p.parent_shop_id=$1 AND ($2::bigint IS NULL OR p.shop_id=$2) ORDER BY p.id DESC").bind(c.shop).bind(id).fetch_all(&mut *c.db).await?;
    let mut panels = HashMap::<i64, Vec<Value>>::new();
    for (shop,mut row,name) in sqlx::query_as::<_,(i64,Value,String)>("SELECT b.shop_id,to_jsonb(b),p.name FROM partner_panel_bindings b JOIN panels p ON p.id=b.parent_panel_id AND p.shop_id=$1 JOIN partner_bot_configs cfg ON cfg.shop_id=b.shop_id AND cfg.parent_shop_id=$1 WHERE ($2::bigint IS NULL OR b.shop_id=$2) ORDER BY b.id").bind(c.shop).bind(id).fetch_all(&mut *c.db).await?{
 policy::project(&mut row,"binding");
 row["panel_name"]=json!(name);
 panels.entry(shop).or_default().push(row);
 }
    let mut summary = summaries(c, id).await?;
    let mut out = vec![];
    for (shop, mut cfg, title, bot, user) in rows {
        policy::project(&mut cfg, "config");
        let mut row = json!({"shop_id":shop,"title":title,"bot_username":bot,"config":cfg,"panels":panels.remove(&shop).unwrap_or_default(),"summary":summary.remove(&shop)});
        if id.is_some() {
            let mut payouts=sqlx::query_scalar::<_,Value>("SELECT to_jsonb(t) FROM (SELECT id,amount,reference,note,paid_at FROM partner_payouts WHERE parent_shop_id=$1 AND shop_id=$2 ORDER BY paid_at DESC,id DESC LIMIT 50)t").bind(c.shop).bind(shop).fetch_all(&mut *c.db).await?;
            for p in &mut payouts {
                timestamps::row(p)
            }
            row["payouts"] = json!(payouts);
            return Ok(row);
        }
        row["customer"] = user;
        out.push(row)
    }
    if id.is_some() {
        return Err(Failure::PartnerMissing("partner_bot_not_found"));
    }
    Ok(json!({"items":out}))
}
pub(super) async fn execute(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    if matches!(r.op, Partner | Partners) {
        return directory(c, r.id).await;
    }
    let id = r.id.ok_or(Failure::NotFound)?;
    let manual = r.op == ManualPay;
    let mut reference = text(r.body, "reference", 128)?.trim().to_owned();
    let note = text(r.body, if manual { "note" } else { "admin_note" }, 1000)?.trim();
    let (shop, amount, method) = if manual {
        (
            id,
            r.body["amount"]
                .as_i64()
                .filter(|n| *n > 0)
                .ok_or_else(|| invalid("amount"))?,
            "manual".to_string(),
        )
    } else {
        let (shop,amount,method,status)=sqlx::query_as::<_,(i64,i64,String,String)>("SELECT r.shop_id,r.amount,r.method,r.status FROM partner_payout_requests r JOIN partner_bot_configs cfg ON cfg.shop_id=r.shop_id AND cfg.parent_shop_id=r.parent_shop_id AND cfg.customer_id=r.customer_id WHERE r.id=$1 AND r.parent_shop_id=$2 FOR UPDATE OF r").bind(id).bind(c.shop).fetch_optional(&mut *c.db).await.map_err(contention)?.ok_or(Failure::PartnerMissing("payout_request_not_found"))?;
        if status != "pending" {
            return Err(Failure::Rule("payout_request_not_pending"));
        }
        let credit = r
            .body
            .get("credit_to_parent_wallet")
            .map_or(Some(false), Value::as_bool)
            .ok_or_else(|| invalid("credit_to_parent_wallet"))?;
        (
            shop,
            amount,
            if credit {
                "parent_wallet".into()
            } else {
                method
            },
        )
    };
    // Fence concurrent withdrawals under REPEATABLE READ before checking matured funds.
    let customer=sqlx::query_scalar::<_,i64>("UPDATE partner_bot_configs p SET updated_at=now() FROM customers u,shops s WHERE p.parent_shop_id=$1 AND p.shop_id=$2 AND u.id=p.customer_id AND u.shop_id=$1 AND s.id=$2 AND s.parent_id=$1 RETURNING p.customer_id").bind(c.shop).bind(shop).fetch_optional(&mut *c.db).await.map_err(contention)?.ok_or(Failure::PartnerMissing("partner_bot_not_found"))?;
    let available = summaries(c, Some(shop))
        .await?
        .remove(&shop)
        .and_then(|v| v["remaining_payable"].as_i64())
        .ok_or(Failure::Unavailable)?;
    if amount <= 0 || amount > available {
        return Err(Failure::Rule("invalid_payout_amount"));
    }
    if method == "parent_wallet" && reference.is_empty() {
        reference = format!("wallet:req:{id}")
    }
    let mut payout=sqlx::query_scalar::<_,Value>("INSERT INTO partner_payouts(parent_shop_id,shop_id,amount,method,reference,note,staff_id,paid_at) VALUES($1,$2,$3,$4,$5,$6,$7,now()) RETURNING jsonb_build_object('id',id,'amount',amount,'reference',reference,'note',note,'paid_at',paid_at)").bind(c.shop).bind(shop).bind(amount).bind(&method).bind(&reference).bind(note).bind(c.staff).fetch_one(&mut *c.db).await?;
    timestamps::row(&mut payout);
    if manual {
        c.audit(
            "partner_bot.payout",
            "shop",
            Some(shop),
            None,
            Some(json!({"amount":amount,"reference":reference})),
        )
        .await?;
        return Ok(json!({"payout":payout,"summary":summaries(c,Some(shop)).await?.remove(&shop)}));
    }
    let pid = payout["id"].as_i64().ok_or(Failure::Unavailable)?;
    if method == "parent_wallet" {
        let mut save = c.db.begin().await?;
        let posted = wallet::apply(
            &mut save,
            c.shop,
            customer,
            amount,
            wallet::Operation::Commission {
                key: &format!("partner_payout:{pid}"),
                memo: Some(&format!("Partner settlement #{id}")),
            },
        )
        .await
        .map_err(|_| Failure::Unavailable)?;
        if !posted.is_some_and(|p| p.created) {
            return Err(Failure::Conflict("partner_payout_conflict"));
        }
        save.commit().await?;
    }
    sqlx::query("UPDATE partner_payout_requests SET status='paid',payout_id=$3,reference=$4,admin_note=$5,reviewed_by_staff_id=$6,reviewed_at=now() WHERE id=$1 AND parent_shop_id=$2").bind(id).bind(c.shop).bind(pid).bind(&reference).bind(note).bind(c.staff).execute(&mut *c.db).await?;
    c.audit(
        "partner_payout_request.approve",
        "partner_payout_request",
        Some(id),
        None,
        Some(json!({"amount":amount,"method":method,"reference":reference})),
    )
    .await?;
    Ok(json!({"id":id,"status":"paid","payout_id":pid,"reference":reference}))
}

pub(super) async fn leaderboard(c: &mut Context<'_>) -> Result<Value> {
    let sql =
        include_str!("leaderboard.sql").replace("/* balances */", include_str!("summary.sql"));
    Ok(sqlx::query_scalar(&sql)
        .bind(c.shop)
        .bind(None::<i64>)
        .fetch_one(&mut *c.db)
        .await?)
}
