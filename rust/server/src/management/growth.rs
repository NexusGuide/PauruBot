use super::*;
pub(super) const FIELDS: &str = "id,text,audience,status,total,sent,failed,blocked,deleted,skipped,scheduled_at,created_at,finished_at";
const FINISHED: &str = "('done','canceled','failed','dead')";
pub(super) async fn execute(
    ctx: &mut Context<'_>,
    r: Request<'_>,
    performance: bool,
) -> Result<Value> {
    let shop = ctx.shop;
    let id = r.id.unwrap_or_default();
    let payload: Value = match r.op {
        Buttons => sqlx::query_scalar(
            "SELECT value FROM shop_settings WHERE shop_id=$1 AND key='broadcast_button_sets'",
        )
        .bind(shop)
        .fetch_optional(&mut *ctx.db)
        .await?
        .unwrap_or_else(|| json!([])),
        Discounts => {
            sqlx::query_scalar(include_str!("discounts.sql"))
                .bind(shop)
                .bind(r.limit)
                .bind(r.offset)
                .bind(performance)
                .fetch_one(&mut *ctx.db)
                .await?
        }
        Gifts => {
            let (total,mut items,username):(i64,Value,Option<String>)=sqlx::query_as("SELECT
 (SELECT count(*) FROM gift_codes WHERE shop_id=$1),
 coalesce(json_agg(g ORDER BY id DESC),'[]'),(SELECT bot_username FROM shops WHERE id=$1)
 FROM (SELECT id,code,amount,max_uses,used_count,new_customers_only,expires_at,is_active,note,created_at,
 is_active AND (expires_at IS NULL OR expires_at>now()) AND (max_uses IS NULL OR used_count<max_uses) AS usable
 FROM gift_codes WHERE shop_id=$1 ORDER BY id DESC LIMIT $2 OFFSET $3) g")
 .bind(shop).bind(r.limit).bind(r.offset).fetch_one(&mut *ctx.db).await?;
            for item in items.as_array_mut().ok_or(Failure::Unavailable)? {
                let usable = item
                    .as_object_mut()
                    .ok_or(Failure::Unavailable)?
                    .remove("usable")
                    == Some(json!(true));
                let code = item["code"].as_str().unwrap_or_default();
                if let Some(name) = username.as_deref().filter(|s| !s.is_empty())
                    && usable
                    && (4..=32).contains(&code.len())
                    && code
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
                {
                    item["start_link"] = json!(format!(
                        "https://t.me/{}?start=gift_{code}",
                        name.trim_start_matches('@')
                    ))
                }
            }
            json!({"total":total,"items":items})
        }
        DiscountUses | GiftUses => {
            let (codes, uses, extra) = if r.op == DiscountUses {
                ("discount_codes", "discount_redemptions", ",r.order_id")
            } else {
                ("gift_codes", "gift_redemptions", "")
            };
            ctx.owned(codes, id).await?;
            let label = super::super::tickets::LABEL;
            let sql = format!(
                "SELECT coalesce(json_agg(t ORDER BY id DESC),'[]') FROM
 (SELECT r.id,c.id customer_id,{label} AS customer,r.amount,r.created_at AS at{extra}
 FROM {uses} r JOIN customers c ON c.shop_id=$1 AND c.id=r.customer_id
 WHERE r.shop_id=$1 AND r.code_id=$2 ORDER BY r.id DESC LIMIT 200) t"
            );
            let items: Value = sqlx::query_scalar(&sql)
                .bind(shop)
                .bind(id)
                .fetch_one(&mut *ctx.db)
                .await?;
            json!({"items":items})
        }
        Broadcasts => {
            let sql=format!("SELECT (SELECT count(*) FROM broadcasts WHERE shop_id=$1),coalesce(json_agg(b ORDER BY id DESC),'[]')
 FROM (SELECT {FIELDS} FROM broadcasts WHERE shop_id=$1 ORDER BY id DESC LIMIT $2 OFFSET $3)b");
            let (total, items): (i64, Value) = sqlx::query_as(&sql)
                .bind(shop)
                .bind(r.limit)
                .bind(r.offset)
                .fetch_one(&mut *ctx.db)
                .await?;
            json!({"total":total,"items":items})
        }
        Failures => {
            ctx.owned("broadcasts", id).await?;
            let (total,items):(i64,Value)=sqlx::query_as("WITH failures AS (SELECT customer_id,reason FROM broadcast_recipients WHERE broadcast_id=$1 AND reason<>'target')
 SELECT (SELECT count(*) FROM failures),coalesce(json_agg(f ORDER BY customer_id),'[]') FROM
 (SELECT * FROM failures ORDER BY customer_id LIMIT $2 OFFSET $3) f")
 .bind(id).bind(r.limit).bind(r.offset).fetch_one(&mut *ctx.db).await?;
            json!({"total":total,"items":items})
        }
        RemoveDiscount | RemoveGift => {
            let (table, entity) = if r.op == RemoveGift {
                ("gift_codes", "gift")
            } else {
                ("discount_codes", "discount")
            };
            let sql = format!(
                "DELETE FROM {table} AS t WHERE shop_id=$1 AND id=$2 RETURNING to_jsonb(t)"
            );
            let mut row: Value = sqlx::query_scalar(&sql)
                .bind(shop)
                .bind(id)
                .fetch_optional(&mut *ctx.db)
                .await?
                .ok_or(Failure::NotFound)?;
            timestamps::row(&mut row);
            ctx.audit(
                &format!("{entity}.delete"),
                entity,
                Some(id),
                Some(row),
                None,
            )
            .await?;
            json!({"ok":true})
        }
        Clear => {
            let sql = format!("DELETE FROM broadcasts WHERE shop_id=$1 AND status IN {FINISHED}");
            let count = sqlx::query(&sql)
                .bind(shop)
                .execute(&mut *ctx.db)
                .await?
                .rows_affected();
            let out = json!({"deleted":count});
            ctx.audit(
                "broadcast.clear",
                "broadcast",
                None,
                None,
                Some(out.clone()),
            )
            .await?;
            out
        }
        _ => return broadcast(ctx, id, r.op).await,
    };
    Ok(timestamps::normalize(payload))
}
async fn broadcast(ctx: &mut Context<'_>, id: i64, op: Op) -> Result<Value> {
    let status: String =
        sqlx::query_scalar("SELECT status FROM broadcasts WHERE shop_id=$1 AND id=$2 FOR UPDATE")
            .bind(ctx.shop)
            .bind(id)
            .fetch_optional(&mut *ctx.db)
            .await?
            .ok_or(Failure::NotFound)?;
    let (action, change) = match op {
        RemoveBroadcast => {
            if !matches!(status.as_str(), "done" | "canceled" | "failed" | "dead") {
                return Err(Failure::Conflict("broadcast_running"));
            }
            sqlx::query("DELETE FROM broadcasts WHERE shop_id=$1 AND id=$2")
                .bind(ctx.shop)
                .bind(id)
                .execute(&mut *ctx.db)
                .await?;
            ctx.audit("broadcast.delete", "broadcast", Some(id), None, None)
                .await?;
            return Ok(json!({"ok":true}));
        }
        Cancel => {
            if matches!(status.as_str(), "done" | "canceled") {
                return Err(Failure::Conflict("already_finished"));
            }
            ("broadcast.cancel", "status='canceled'")
        }
        Pause => {
            if !matches!(status.as_str(), "queued" | "running") {
                return Err(Failure::Conflict("not_pausable"));
            }
            ("broadcast.pause", "status='paused'")
        }
        Resume => {
            if status != "paused" {
                return Err(Failure::Conflict("not_paused"));
            }
            ("broadcast.resume", "status='queued',run=run+1")
        }
        _ => return Err(Failure::Unavailable),
    };
    let sql = format!(
        "WITH b AS (UPDATE broadcasts SET {change},updated_at=now() WHERE shop_id=$1 AND id=$2 RETURNING {FIELDS}) SELECT row_to_json(b) FROM b"
    );
    let mut row: Value = sqlx::query_scalar(&sql)
        .bind(ctx.shop)
        .bind(id)
        .fetch_one(&mut *ctx.db)
        .await?;
    if op == Resume {
        sqlx::query("INSERT INTO jobs(shop_id,queue,kind,payload,status,attempts,max_attempts,dedupe_key,run_at,created_at,updated_at)
 SELECT shop_id,'broadcast','run',jsonb_strip_nulls(jsonb_build_object('broadcast_id',id,'run',run,'_cid',$3::text)),
 'queued',0,8,'broadcast:'||id||':run:'||run,greatest(now()+interval '15 seconds',scheduled_at),now(),now()
 FROM broadcasts WHERE shop_id=$1 AND id=$2")
 .bind(ctx.shop).bind(id).bind(ctx.cid).execute(&mut *ctx.db).await?;
    }
    ctx.audit(action, "broadcast", Some(id), None, None).await?;
    timestamps::row(&mut row);
    Ok(row)
}

pub(super) fn valid_button(v: &Value) -> bool {
    let Some(obj) = v.as_object() else {
        return false;
    };
    if obj
        .iter()
        .any(|(k, v)| !matches!(k.as_str(), "text" | "url" | "action") || !v.is_string())
    {
        return false;
    }
    if let Some(action) = obj.get("action") {
        return !obj.contains_key("url")
            && matches!(
                action.as_str(),
                Some(
                    "home"
                        | "buy"
                        | "services"
                        | "wallet"
                        | "trial"
                        | "referral"
                        | "tickets"
                        | "guide"
                        | "accounts"
                        | "reseller"
                        | "miniapp"
                        | "wheel"
                        | "lottery"
                        | "apps"
                        | "language"
                )
            );
    }
    v["text"].as_str().is_some_and(|s| !s.trim().is_empty())
        && v["url"]
            .as_str()
            .is_some_and(|s| s.starts_with("https://") || s.starts_with("tg://"))
}
pub(super) async fn buttons(ctx: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    sqlx::query("SELECT id FROM shops WHERE id=$1 FOR UPDATE")
        .bind(ctx.shop)
        .execute(&mut *ctx.db)
        .await?;
    let mut sets:Value=sqlx::query_scalar("SELECT value FROM shop_settings WHERE shop_id=$1 AND key='broadcast_button_sets' FOR UPDATE").bind(ctx.shop).fetch_optional(&mut *ctx.db).await?.unwrap_or_else(||json!([]));
    let items = sets.as_array_mut().ok_or(Failure::Unavailable)?;
    let result = if r.op == DeleteButtons {
        let id = r.set_id.ok_or(Failure::NotFound)?;
        let len = items.len();
        items.retain(|v| v["id"] != id);
        if len == items.len() {
            return Err(Failure::NotFound);
        }
        json!({"ok":true})
    } else {
        let name = r.body["name"]
            .as_str()
            .filter(|s| s.chars().count() <= 64 && !s.trim().is_empty())
            .ok_or(Failure::Rule("bad_button"))?
            .trim();
        let buttons = r.body["buttons"]
            .as_array()
            .filter(|a| (1..=6).contains(&a.len()) && a.iter().all(valid_button))
            .ok_or(Failure::Rule("bad_button"))?;
        if items.len() >= 100
            || items.iter().any(|v| {
                v["name"]
                    .as_str()
                    .is_some_and(|s| s.to_lowercase() == name.to_lowercase())
            })
        {
            return Err(Failure::Conflict("button_set_conflict"));
        }
        let mut bytes = [0u8; 12];
        getrandom::getrandom(&mut bytes).map_err(|_| Failure::Unavailable)?;
        let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let value = json!({"id":id,"name":name,"buttons":buttons});
        items.push(value.clone());
        value
    };
    sqlx::query("INSERT INTO shop_settings(shop_id,key,value) VALUES($1,'broadcast_button_sets',$2) ON CONFLICT(shop_id,key) DO UPDATE SET value=excluded.value")
 .bind(ctx.shop).bind(sets).execute(&mut *ctx.db).await?;
    Ok(result)
}
