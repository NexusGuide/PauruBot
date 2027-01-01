use super::*;
pub(super) const TOPICS: &[&str] = &[
    "all",
    "orders",
    "payments",
    "receipts",
    "users",
    "errors",
    "services",
    "crons",
    "reports",
    "backups",
    "resellers",
    "panels",
    "tickets",
    "trials",
    "referrals",
    "other",
];
pub(super) const KINDS: &[&str] = &[
    "purchase",
    "renew",
    "trial",
    "upgrade",
    "extra_volume",
    "extra_days",
    "move",
];
impl Request<'_> {
    pub(crate) async fn finish_report(self, app: &App, shop: i64, data: &mut Value) -> Result<()> {
        if matches!(self.op, TicketClose | TicketResolve)
            && let Some(id) = self.id
            && let Ok(mut cache) = app.cache.get_multiplexed_async_connection().await
        {
            let _: redis::RedisResult<i64> = redis::cmd("DEL")
                .arg(format!("mark:ticket_alerted:{id}"))
                .query_async(&mut cache)
                .await;
        }
        if matches!(self.op, Crons | MigrationLast) {
            return system::finish(app, shop, self.op, data).await;
        }
        if self.op != Channels {
            return Ok(());
        }
        let mut keys = vec![];
        for (field, prefix) in [("forced", "join"), ("trust", "trust")] {
            for row in data[field].as_array().ok_or(Failure::Unavailable)? {
                let chat = &row["chat_id"];
                let chat = chat
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| chat.to_string());
                keys.push(format!("mark:{prefix}:{shop}:{chat}"))
            }
        }
        if keys.is_empty() {
            return Ok(());
        }
        let mut cache = app.redis.get().ok_or(Failure::Unavailable)?.clone();
        let values: Vec<Option<String>> = redis::cmd("MGET")
            .arg(&keys)
            .query_async(&mut cache)
            .await
            .map_err(|_| Failure::Unavailable)?;
        let mut warnings = values.into_iter();
        for field in ["forced", "trust"] {
            for row in data[field].as_array_mut().ok_or(Failure::Unavailable)? {
                row["warning"] = json!(warnings.next().ok_or(Failure::Unavailable)?)
            }
        }
        Ok(())
    }
}
pub(super) async fn read(ctx: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let shop = ctx.shop;
    if r.op == ConnectionHealth {
        return Ok(sqlx::query_scalar(include_str!("connection.sql"))
            .bind(shop)
            .fetch_one(&mut *ctx.db)
            .await?);
    }
    if r.op == Panels {
        let items = sqlx::query_scalar::<_, Value>(include_str!("panels.sql"))
            .bind(shop)
            .fetch_all(&mut *ctx.db)
            .await?;
        return Ok(json!({"items":items}));
    }
    if r.op == Channels {
        let mut data = json!({"topics":TOPICS,"trust_kinds":KINDS});
        for (key, table, cols, order) in [
            (
                "forced",
                "forced_channels",
                "id,chat_id,title,url,is_active,sort",
                "sort,id",
            ),
            (
                "trust",
                "trust_channels",
                "id,chat_id,title,url,kinds,is_active,sort",
                "sort,id",
            ),
            (
                "logs",
                "log_channels",
                "id,topic,chat_id,thread_id",
                "topic",
            ),
            (
                "contacts",
                "support_contacts",
                "id,title,url,sort",
                "sort,id",
            ),
        ] {
            let sql = format!(
                "SELECT coalesce(json_agg(t ORDER BY {order}),'[]') FROM (SELECT {cols} FROM {table} WHERE shop_id=$1)t"
            );
            data[key] = sqlx::query_scalar(&sql)
                .bind(shop)
                .fetch_one(&mut *ctx.db)
                .await?;
        }
        return Ok(data);
    }
    if r.op == Domains {
        let mut rows:Value=sqlx::query_scalar("SELECT coalesce(json_agg(t ORDER BY id),'[]') FROM (SELECT id,host,for_links,status,error,checked_at,cert_expires_at,cert_issuer,created_at FROM shop_domains WHERE shop_id=$1)t").bind(shop).fetch_one(&mut *ctx.db).await?;
        for row in rows.as_array_mut().ok_or(Failure::Unavailable)? {
            timestamps::row(row)
        }
        let main = std::env::var("PUBLIC_URL")
            .ok()
            .and_then(|v| reqwest::Url::parse(&v).ok())
            .and_then(|url| {
                url.host_str()
                    .map(|h| h.trim_end_matches('.').to_lowercase())
            });
        return Ok(json!({"main":main,"domains":rows,"limit":20}));
    }
    let items: Value = if r.op == Stuck {
        sqlx::query_scalar(include_str!("stuck.sql"))
            .bind(shop)
            .fetch_one(&mut *ctx.db)
            .await?
    } else {
        let status = match r.status {
            None | Some("all") => None,
            Some("pending" | "approved" | "rejected") => r.status,
            _ => return Err(Failure::Invalid(vec!["status"])),
        };
        let (table, extra, join) = if r.op == Claims {
            (
                "service_claims",
                "r.panel_username,CASE WHEN p.id IS NOT NULL THEN json_build_object('id',p.id,'name',p.name) END AS panel",
                "LEFT JOIN panels p ON p.shop_id=r.shop_id AND p.id=r.panel_id",
            )
        } else {
            (
                "cancellation_requests",
                "r.reason,r.quoted_refund,r.refund_amount,r.staff_note,CASE WHEN p.id IS NOT NULL THEN json_build_object('id',p.id,'label',coalesce(nullif(p.label,''),p.panel_username),'username',p.panel_username) END AS service",
                "LEFT JOIN services p ON p.shop_id=r.shop_id AND p.id=r.service_id",
            )
        };
        let sql=format!("SELECT coalesce(json_agg(t ORDER BY id DESC),'[]') FROM (
 SELECT r.id,r.status,r.service_id,r.created_at,r.decided_at,r.decided_by,
 CASE WHEN c.id IS NOT NULL THEN json_build_object('id',c.id,'name',coalesce('@'||nullif(c.username,''),nullif(c.first_name,''),c.telegram_id::text)) END AS customer,
 {extra} FROM {table} r LEFT JOIN customers c ON c.shop_id=r.shop_id AND c.id=r.customer_id {join}
 WHERE r.shop_id=$1 AND ($2::text IS NULL OR r.status=$2) ORDER BY r.id DESC LIMIT 200)t");
        sqlx::query_scalar(&sql)
            .bind(shop)
            .bind(status)
            .fetch_one(&mut *ctx.db)
            .await?
    };
    Ok(timestamps::normalize(json!({"items":items})))
}
