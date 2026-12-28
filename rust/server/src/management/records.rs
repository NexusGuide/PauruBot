use super::*;
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Location,
    Category,
    Department,
    Reply,
    Contact,
    Group,
    Trust,
    Forced,
    Log,
}
impl Kind {
    fn spec(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Location => ("locations", "location", "title,flag,sort,is_active"),
            Category => ("categories", "category", "title,sort,is_active,parent_id"),
            Department => (
                "ticket_departments",
                "ticket_department",
                "title,sort,is_active,log_chat_id,log_thread_id",
            ),
            Reply => (
                "canned_replies",
                "canned_reply",
                "title,text,department_id,sort",
            ),
            Contact => ("support_contacts", "contact", "title,url,sort"),
            Group => (
                "reseller_groups",
                "reseller_group",
                "title,discount_percent,min_topup,max_active_services,is_active,hidden_panel_ids",
            ),
            Trust => (
                "trust_channels",
                "channel",
                "chat_id,title,url,kinds,is_active,sort",
            ),
            Forced => (
                "forced_channels",
                "channel",
                "chat_id,title,url,is_active,sort",
            ),
            Log => ("log_channels", "channel", "topic,chat_id,thread_id"),
        }
    }
    fn action(self, delete: bool, existing: bool) -> String {
        let op = if delete {
            "delete"
        } else if existing {
            "update"
        } else {
            "create"
        };
        let channel = if delete { "remove" } else { "set" };
        match self {
            Contact => if delete {
                "contact.remove"
            } else {
                "contact.add"
            }
            .into(),
            Forced => format!("channel.forced_{channel}"),
            Trust => format!("channel.trust_{channel}"),
            Log => format!("channel.log_{channel}"),
            _ => format!("{}.{op}", self.spec().1),
        }
    }
}
fn invalid(key: &'static str) -> Failure {
    Failure::Invalid(vec![key])
}
fn text(body: &Value, key: &'static str, min: usize, max: usize) -> Result<Value> {
    let s = body[key]
        .as_str()
        .filter(|s| !s.contains('\0') && (min..=max).contains(&s.chars().count()))
        .ok_or_else(|| invalid(key))?;
    Ok(json!(s))
}
fn optional(b: &Value, k: &'static str) -> Result<Option<i64>> {
    if b[k].is_null() {
        Ok(None)
    } else {
        Ok(Some(b[k].as_i64().ok_or_else(|| invalid(k))?))
    }
}
fn project(row: &Value, cols: &str) -> Value {
    let mut v = json!({});
    for name in cols.split(',') {
        v[name] = row[name].clone()
    }
    v
}
async fn values(ctx: &mut Context<'_>, k: Kind, b: &Value, old: Option<&Value>) -> Result<Value> {
    let patch = matches!(k, Trust | Forced);
    let mut v = if patch {
        project(old.ok_or(Failure::NotFound)?, k.spec().2)
    } else {
        json!({})
    };
    for key in k.spec().2.split(',') {
        if patch
            && (b[key].is_null()
                || key == "chat_id"
                || (k == Trust && matches!(key, "url" | "title")))
        {
            continue;
        }
        v[key] = match key {
            "title" | "url" if k == Forced => json!(
                text(b, key, 0, if key == "title" { 96 } else { 255 })?
                    .as_str()
                    .unwrap()
                    .trim()
            ),
            "title" => text(b, key, 1, 64)?,
            "text" => text(b, key, 1, 4000)?,
            "url" => {
                let url = text(b, key, 8, 255)?;
                let s = url.as_str().unwrap();
                if !s.starts_with("https://") && !s.starts_with("tg://") {
                    return Err(invalid(key));
                }
                url
            }
            "flag" if b[key].is_null() => Value::Null,
            "flag" => text(b, key, 0, 16)?,
            "sort" => json!(match b.get(key) {
                None => 0,
                Some(n) => n
                    .as_i64()
                    .and_then(|i| i32::try_from(i).ok())
                    .ok_or_else(|| invalid(key))?,
            }),
            "is_active" => json!(match b.get(key) {
                None => true,
                Some(x) => x.as_bool().ok_or_else(|| invalid(key))?,
            }),
            "log_chat_id" | "thread_id" => json!(optional(b, key)?),
            "chat_id" => json!(b[key].as_i64().ok_or_else(|| invalid(key))?),
            "log_thread_id" | "max_active_services" => {
                let n = optional(b, key)?;
                if n.is_some_and(|x| x < 1 || (key == "max_active_services" && x > i32::MAX as i64))
                {
                    return Err(invalid(key));
                }
                json!(n)
            }
            "min_topup" | "discount_percent" => {
                let n = if key == "min_topup" && b.get(key).is_none() {
                    0
                } else {
                    b[key].as_i64().ok_or_else(|| invalid(key))?
                };
                if n < 0 || (key == "discount_percent" && n > 100) {
                    return Err(invalid(key));
                }
                json!(n)
            }
            "hidden_panel_ids" => {
                let mut ids = if let Some(value) = b.get(key) {
                    serde_json::from_value::<Vec<i64>>(value.clone()).map_err(|_| invalid(key))?
                } else {
                    vec![]
                };
                if ids.len() > 200 {
                    return Err(invalid(key));
                }
                ids.sort_unstable();
                ids.dedup();
                let count: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM panels WHERE shop_id=$1 AND id=ANY($2)",
                )
                .bind(ctx.shop)
                .bind(&ids)
                .fetch_one(&mut *ctx.db)
                .await?;
                if count as usize != ids.len() {
                    return Err(Failure::NotFound);
                }
                json!(ids)
            }
            "department_id" => {
                let id = optional(b, key)?;
                if let Some(id) = id {
                    ctx.owned("ticket_departments", id).await?
                }
                json!(id)
            }
            "parent_id" => {
                let parent = optional(b, key)?;
                if let Some(pid) = parent {
                    let id = old.and_then(|r| r["id"].as_i64());
                    let deep:bool=sqlx::query_scalar("SELECT parent_id IS NOT NULL OR coalesce(id=$3,false) OR EXISTS(SELECT FROM categories WHERE shop_id=$1 AND parent_id=$3) FROM categories WHERE shop_id=$1 AND id=$2 FOR UPDATE")
 .bind(ctx.shop).bind(pid).bind(id).fetch_optional(&mut *ctx.db).await?.ok_or(Failure::NotFound)?;
                    if deep {
                        return Err(Failure::Rule("category_too_deep"));
                    }
                }
                json!(parent)
            }
            "topic" => {
                let topic = b[key].as_str().ok_or_else(|| invalid(key))?;
                if !reports::TOPICS.contains(&topic) {
                    return Err(Failure::Rule("unknown_topic"));
                }
                json!(topic)
            }
            "kinds" => {
                let mut kinds = serde_json::from_value::<Vec<String>>(b[key].clone())
                    .map_err(|_| invalid(key))?;
                kinds.sort();
                kinds.dedup();
                let n = kinds.len();
                kinds.retain(|s| reports::KINDS.contains(&s.as_str()));
                if kinds.is_empty() {
                    return Err(Failure::Rule("kinds_required"));
                }
                if kinds.len() != n {
                    return Err(Failure::Rule("unknown_kind"));
                }
                json!(kinds)
            }
            _ => return Err(Failure::Unavailable),
        }
    }
    Ok(v)
}
pub(super) async fn change(ctx: &mut Context<'_>, req: Request<'_>, k: Kind) -> Result<Value> {
    let (table, entity, cols) = k.spec();
    let mut before = None;
    if let Some(id) = req.id {
        let sql =
            format!("SELECT to_jsonb(t) FROM {table} t WHERE shop_id=$1 AND id=$2 FOR UPDATE");
        let mut row: Value = sqlx::query_scalar(&sql)
            .bind(ctx.shop)
            .bind(id)
            .fetch_optional(&mut *ctx.db)
            .await?
            .ok_or(Failure::NotFound)?;
        timestamps::row(&mut row);
        before = Some(row);
        if matches!(req.op, Remove(_)) {
            let reply = remove(ctx, k, id).await?;
            if !matches!(k, Location | Category) {
                before = None
            }
            ctx.audit(
                &k.action(true, true),
                entity,
                Some(id),
                before,
                reply.get("plans_moved").map(|m| json!({"plans_moved":m})),
            )
            .await?;
            return Ok(reply);
        }
    }
    let v = values(ctx, k, req.body, before.as_ref()).await?;
    // Identifiers are from Kind::spec only. JSON values remain bound parameters.
    let source = format!("jsonb_populate_record(NULL::{table},$2::jsonb) AS src");
    let sql = if req.id.is_some() {
        format!(
            "UPDATE {table} AS t SET ({cols})=(SELECT {cols} FROM {source}) WHERE t.shop_id=$1 AND t.id=$3 RETURNING to_jsonb(t)"
        )
    } else {
        let conflict = if k == Log {
            "ON CONFLICT(shop_id,topic) DO UPDATE SET chat_id=excluded.chat_id,thread_id=excluded.thread_id"
        } else {
            ""
        };
        format!(
            "INSERT INTO {table} AS t(shop_id,created_at,{cols}) SELECT $1,now(),{cols} FROM {source} {conflict} RETURNING to_jsonb(t)"
        )
    };
    let mut q = sqlx::query_scalar(&sql).bind(ctx.shop).bind(&v);
    if let Some(id) = req.id {
        q = q.bind(id)
    }
    let mut row: Value = q.fetch_one(&mut *ctx.db).await?;
    timestamps::row(&mut row);
    let id = row["id"].as_i64().ok_or(Failure::Unavailable)?;
    let after = match k {
        Reply => {
            before = None;
            project(&v, "title,department_id")
        }
        Department => {
            before = before.map(|r| project(&r, cols));
            v
        }
        Contact | Log => v,
        Forced | Trust => {
            before = before.map(|r| project(&r, cols));
            v
        }
        _ => row.clone(),
    };
    ctx.audit(
        &k.action(false, req.id.is_some()),
        entity,
        Some(id),
        before,
        Some(after),
    )
    .await?;
    let mut out = project(&row, cols);
    out["id"] = json!(id);
    Ok(out)
}
async fn remove(ctx: &mut Context<'_>, k: Kind, id: i64) -> Result<Value> {
    let mut reply = json!({"ok":true});
    if k == Category {
        sqlx::query("UPDATE categories SET parent_id=NULL WHERE shop_id=$1 AND parent_id=$2")
            .bind(ctx.shop)
            .bind(id)
            .execute(&mut *ctx.db)
            .await?;
        let mut moved = 0;
        for table in ["plans", "account_plans"] {
            let sql = format!(
                "UPDATE {table} SET category_id=NULL,updated_at=now() WHERE shop_id=$1 AND category_id=$2"
            );
            moved += sqlx::query(&sql)
                .bind(ctx.shop)
                .bind(id)
                .execute(&mut *ctx.db)
                .await?
                .rows_affected();
        }
        reply = json!({"deleted":true,"plans_moved":moved})
    }
    if k == Location {
        let (used,custom):(bool,bool)=sqlx::query_as("SELECT EXISTS(SELECT FROM plans WHERE shop_id=$1 AND location_id=$2 AND (panel_id IS NULL OR delivery='stock')),EXISTS(SELECT FROM shop_settings WHERE shop_id=$1 AND key='custom_location_id' AND value::jsonb=to_jsonb($2::bigint))").bind(ctx.shop).bind(id).fetch_one(&mut *ctx.db).await?;
        if used {
            return Err(Failure::Conflict("location_in_use"));
        }
        if custom {
            return Err(Failure::Conflict("location_in_use_custom"));
        }
        for table in ["plans", "panels"] {
            let sql = format!(
                "UPDATE {table} SET location_id=NULL,updated_at=now() WHERE shop_id=$1 AND location_id=$2"
            );
            sqlx::query(&sql)
                .bind(ctx.shop)
                .bind(id)
                .execute(&mut *ctx.db)
                .await?;
        }
        reply = json!({"deleted":true})
    }
    let sql = format!("DELETE FROM {} WHERE shop_id=$1 AND id=$2", k.spec().0);
    sqlx::query(&sql)
        .bind(ctx.shop)
        .bind(id)
        .execute(&mut *ctx.db)
        .await?;
    Ok(reply)
}
pub(super) async fn price(ctx: &mut Context<'_>, b: &Value) -> Result<Value> {
    let plan = b["plan_id"].as_i64().ok_or_else(|| invalid("plan_id"))?;
    let group = optional(b, "group_id")?;
    let profile = optional(b, "profile_id")?;
    let price = optional(b, "price")?;
    if price.is_some_and(|p| !(1..=100_000_000_000).contains(&p)) {
        return Err(invalid("price"));
    }
    if group.is_some() == profile.is_some() {
        return Err(Failure::Rule("group_or_profile"));
    }
    ctx.owned("plans", plan).await?;
    if let Some(id) = group {
        ctx.owned("reseller_groups", id).await?
    }
    if let Some(id) = profile {
        ctx.owned("reseller_profiles", id).await?
    }
    let prior:Option<Value>=sqlx::query_scalar("SELECT to_jsonb(r) FROM reseller_prices r WHERE shop_id=$1 AND plan_id=$2 AND (group_id=$3 OR profile_id=$4) FOR UPDATE").bind(ctx.shop).bind(plan).bind(group).bind(profile).fetch_optional(&mut *ctx.db).await?;
    let cols = "id,plan_id,group_id,profile_id,price";
    let old = prior.map(|r| project(&r, cols));
    let item = match (&old, price) {
        (Some(row), None) => {
            sqlx::query("DELETE FROM reseller_prices WHERE shop_id=$1 AND id=$2")
                .bind(ctx.shop)
                .bind(row["id"].as_i64())
                .execute(&mut *ctx.db)
                .await?;
            None
        }
        (None, None) => None,
        (Some(row), Some(p)) => {
            sqlx::query("UPDATE reseller_prices SET price=$3 WHERE shop_id=$1 AND id=$2")
                .bind(ctx.shop)
                .bind(row["id"].as_i64())
                .bind(p)
                .execute(&mut *ctx.db)
                .await?;
            let mut item = row.clone();
            item["price"] = json!(p);
            Some(item)
        }
        (None, Some(p)) => {
            let id:i64=sqlx::query_scalar("INSERT INTO reseller_prices(shop_id,plan_id,group_id,profile_id,price,created_at) VALUES($1,$2,$3,$4,$5,now()) RETURNING id").bind(ctx.shop).bind(plan).bind(group).bind(profile).bind(p).fetch_one(&mut *ctx.db).await?;
            Some(json!({"id":id,"plan_id":plan,"group_id":group,"profile_id":profile,"price":p}))
        }
    };
    ctx.audit("reseller_price.set", "plan", Some(plan), old, item.clone())
        .await?;
    Ok(json!({"item":item}))
}
