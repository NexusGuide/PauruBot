use super::super::tickets::{COLUMNS, WAIT};
use super::*;

pub(super) async fn edit(ctx: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let id = r.id.ok_or(Failure::NotFound)?;
    let sql = format!(
        "SELECT row_to_json(ticket) FROM (SELECT {COLUMNS},{WAIT} AS awaiting FROM tickets t WHERE t.shop_id=$1 AND t.id=$2 FOR UPDATE)ticket"
    );
    let mut row: Value = sqlx::query_scalar(&sql)
        .bind(ctx.shop)
        .bind(id)
        .fetch_optional(&mut *ctx.db)
        .await?
        .ok_or(Failure::NotFound)?;
    if r.op == Note {
        let text = r.body["text"]
            .as_str()
            .filter(|s| !s.contains('\0') && (1..=4000).contains(&s.chars().count()))
            .ok_or(Failure::Invalid(vec!["text"]))?;
        let note:i64=sqlx::query_scalar("INSERT INTO ticket_messages(ticket_id,author_type,author_id,text,is_internal,created_at) VALUES($1,'staff',$2,$3,true,now()) RETURNING id")
 .bind(id).bind(ctx.staff).bind(text).fetch_one(&mut *ctx.db).await?;
        sqlx::query("UPDATE tickets SET updated_at=now() WHERE shop_id=$1 AND id=$2")
            .bind(ctx.shop)
            .bind(id)
            .execute(&mut *ctx.db)
            .await?;
        return Ok(json!({"id":note}));
    }
    if r.op == Reopen {
        if row["status"] == "closed" {
            sqlx::query("UPDATE tickets SET status='open',closed_at=NULL,updated_at=now() WHERE shop_id=$1 AND id=$2").bind(ctx.shop).bind(id).execute(&mut *ctx.db).await?;
            ctx.audit("ticket.reopen", "ticket", Some(id), None, None)
                .await?;
        }
    } else {
        let mut before = json!({});
        let mut changes = json!({});
        for key in [
            "priority",
            "department_id",
            "assigned_staff_id",
            "is_complaint",
        ] {
            let Some(value) = r.body.get(key) else {
                continue;
            };
            if value.is_null() && matches!(key, "priority" | "is_complaint") {
                continue;
            }
            let invalid = || Failure::Invalid(vec![key]);
            if !value.is_null() {
                match key {
                    "assigned_staff_id" => {
                        let staff = value.as_i64().ok_or_else(invalid)?;
                        if !sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM staff WHERE shop_id=$1 AND id=$2 AND is_active AND role<>'reseller')").bind(ctx.shop).bind(staff).fetch_one(&mut *ctx.db).await?{return Err(Failure::NotFound)}
                    }
                    "department_id" => {
                        let department = value.as_i64().ok_or_else(invalid)?;
                        if !sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM ticket_departments WHERE shop_id=$1 AND id=$2)").bind(ctx.shop).bind(department).fetch_one(&mut *ctx.db).await?{return Err(Failure::Rule("ticket_department_unknown"))}
                    }
                    "is_complaint" if !value.is_boolean() => return Err(invalid()),
                    "priority"
                        if !matches!(
                            value.as_str(),
                            Some("low" | "normal" | "high" | "urgent")
                        ) =>
                    {
                        return Err(invalid());
                    }
                    _ => (),
                }
            }
            if row[key] != *value {
                before[key] = row[key].clone();
                row[key] = value.clone();
                changes[key] = value.clone()
            }
        }
        if changes != json!({}) {
            sqlx::query("UPDATE tickets SET priority=$3,department_id=$4,assigned_staff_id=$5,is_complaint=$6,updated_at=now() WHERE shop_id=$1 AND id=$2")
 .bind(ctx.shop).bind(id).bind(row["priority"].as_str()).bind(row["department_id"].as_i64()).bind(row["assigned_staff_id"].as_i64()).bind(row["is_complaint"].as_bool()).execute(&mut *ctx.db).await?;
            ctx.audit(
                "ticket.update",
                "ticket",
                Some(id),
                Some(before),
                Some(changes),
            )
            .await?;
        }
    }
    let mut ticket: Value = sqlx::query_scalar(&sql)
        .bind(ctx.shop)
        .bind(id)
        .fetch_one(&mut *ctx.db)
        .await?;
    timestamps::row(&mut ticket);
    let mut result = json!({"ticket":ticket});
    if r.op == Reopen {
        result["ok"] = json!(true)
    }
    Ok(result)
}

fn field<'a>(body: &'a Value, key: &'static str, max: usize) -> Result<&'a str> {
    body[key]
        .as_str()
        .filter(|s| !s.contains('\0') && (1..=max).contains(&s.chars().count()))
        .ok_or(Failure::Invalid(vec![key]))
}
async fn open(ctx: &mut Context<'_>, customer: i64, b: &Value) -> Result<i64> {
    let subject = field(b, "subject", 128)?.trim();
    let dept = if b["department_id"].is_null() {
        None
    } else {
        Some(
            b["department_id"]
                .as_i64()
                .ok_or(Failure::Invalid(vec!["department_id"]))?,
        )
    };
    sqlx::query("SELECT id FROM customers WHERE id=$1 AND shop_id=$2 FOR UPDATE")
        .bind(customer)
        .bind(ctx.shop)
        .fetch_optional(&mut *ctx.db)
        .await?
        .ok_or(Failure::NotFound)?;
    if sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM tickets WHERE shop_id=$1 AND customer_id=$2 AND status<>'closed'",
    )
    .bind(ctx.shop)
    .bind(customer)
    .fetch_one(&mut *ctx.db)
    .await?
        >= 3
    {
        return Err(Failure::Conflict("ticket_limit"));
    }
    if let Some(d) = dept {
        sqlx::query("SELECT id FROM ticket_departments WHERE id=$1 AND shop_id=$2 AND is_active")
            .bind(d)
            .bind(ctx.shop)
            .fetch_optional(&mut *ctx.db)
            .await?
            .ok_or(Failure::Conflict("ticket_department_unknown"))?;
    }
    Ok(sqlx::query_scalar("INSERT INTO tickets(shop_id,customer_id,subject,status,source,department_id,priority,created_at,updated_at) VALUES($1,$2,$3,'open','panel',$4,'normal',now(),now()) RETURNING id::bigint")
        .bind(ctx.shop).bind(customer).bind(if subject.is_empty(){"-"}else{subject}).bind(dept).fetch_one(&mut *ctx.db).await?)
}

async fn decision(ctx: &mut Context<'_>, id: i64, b: &Value) -> Result<Option<i64>> {
    let duplicate = if b["duplicate_of"].is_null() {
        None
    } else {
        Some(
            b["duplicate_of"]
                .as_i64()
                .filter(|n| *n > 0)
                .ok_or(Failure::Invalid(vec!["duplicate_of"]))?,
        )
    };
    if !b["reason"].is_null()
        && !b["reason"]
            .as_str()
            .is_some_and(|s| s.chars().count() <= 1000 && !s.contains('\0'))
    {
        return Err(Failure::Invalid(vec!["reason"]));
    }
    if duplicate.is_some() != b["reason"].is_null()
        || b["reason"].as_str().is_some_and(|s| s.trim().is_empty())
    {
        return Err(Failure::Conflict("ticket_decision_invalid"));
    }
    if let Some(other) = duplicate {
        if other == id {
            return Err(Failure::Conflict("ticket_duplicate_invalid"));
        }
        sqlx::query(
            "SELECT id FROM tickets WHERE shop_id=$1 AND id IN ($2,$3) ORDER BY id FOR UPDATE",
        )
        .bind(ctx.shop)
        .bind(id)
        .bind(other)
        .fetch_all(&mut *ctx.db)
        .await?;
    }
    Ok(duplicate)
}

pub(super) async fn write(ctx: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    use crate::mini::media;
    use pauru_core::messages;
    let own = if let Some(profile) = r.report_profile {
        if matches!(r.op, TicketFile | TicketResolve) {
            return Err(Failure::NotFound);
        }
        Some(sqlx::query_scalar::<_,i64>("SELECT customer_id FROM reseller_profiles WHERE shop_id=$1 AND id=$2 AND is_active AND (expires_at IS NULL OR expires_at>now())")
            .bind(ctx.shop).bind(profile).fetch_optional(&mut *ctx.db).await?.ok_or(Failure::NotFound)?)
    } else {
        None
    };
    let id = if r.op == TicketOpen {
        open(ctx, own.ok_or(Failure::NotFound)?, r.body).await?
    } else {
        r.id.ok_or(Failure::NotFound)?
    };
    let duplicate = if r.op == TicketResolve {
        decision(ctx, id, r.body).await?
    } else {
        None
    };
    let (customer,subject,status,locale):(i64,String,String,String)=sqlx::query_as("SELECT t.customer_id,t.subject,t.status,coalesce(nullif(c.locale,''),s.default_locale) FROM tickets t JOIN customers c ON c.id=t.customer_id AND c.shop_id=t.shop_id JOIN shops s ON s.id=t.shop_id WHERE t.shop_id=$1 AND t.id=$2 AND ($3::bigint IS NULL OR t.customer_id=$3) FOR UPDATE OF t")
        .bind(ctx.shop).bind(id).bind(own).fetch_optional(&mut *ctx.db).await?.ok_or(Failure::NotFound)?;
    if status == "closed" {
        return if r.op == TicketClose {
            Ok(json!({"ok":true}))
        } else {
            Err(Failure::Conflict("ticket_closed"))
        };
    }
    let mut final_message = None;
    if r.op != TicketClose {
        let mut file = None;
        let text = match r.op {
            TicketResolve => {
                if let Some(other) = duplicate {
                    sqlx::query("SELECT id FROM tickets WHERE shop_id=$1 AND id=$2 AND customer_id=$3 AND status<>'closed'").bind(ctx.shop).bind(other).bind(customer).fetch_optional(&mut *ctx.db).await?.ok_or(Failure::Conflict("ticket_duplicate_invalid"))?;
                    messages::lookup(&locale, "ticket_duplicate_final")
                        .replace("{id}", &other.to_string())
                } else {
                    messages::lookup(&locale, "ticket_reject_final").replace(
                        "{reason}",
                        r.body["reason"].as_str().unwrap_or_default().trim(),
                    )
                }
            }
            TicketFile => {
                let (headers, bytes) = r.upload.ok_or(Failure::Invalid(vec![]))?;
                let mime = headers
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .split(';')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase();
                let map = |e: crate::mini::Fail| Failure::HttpError(e.0, e.1);
                let f = media::validate(bytes.clone(), mime).await.map_err(map)?;
                media::quota(ctx.db, ctx.shop, customer, id, f.data.len() as i64)
                    .await
                    .map_err(map)?;
                file = Some(f);
                let raw = headers
                    .get("x-ticket-caption")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default();
                let encoded = format!("v={}", raw.replace('+', "%2B").replace('&', "%26"));
                form_urlencoded::parse(encoded.as_bytes())
                    .next()
                    .map(|(_, v)| v.trim().chars().filter(|c| *c != '\0').take(1000).collect())
                    .unwrap_or_default()
            }
            _ => field(r.body, "text", 4000)?.to_owned(),
        };
        let staff = own.is_none();
        let kind = file.as_ref().map(|f| {
            if f.mime.starts_with("image/") {
                "photo"
            } else {
                "document"
            }
        });
        let msg:i64=sqlx::query_scalar("INSERT INTO ticket_messages(ticket_id,author_type,author_id,text,is_internal,created_at,attachment_kind,attachment_size,attachment_data,attachment_mime,attachment_name)
            VALUES($1,$2,$3,nullif($4,''),false,now(),$5,$6,$7,$8,$9) RETURNING id::bigint")
            .bind(id).bind(if staff{"staff"}else{"customer"}).bind(own.unwrap_or(ctx.staff)).bind(text).bind(kind).bind(file.as_ref().map(|f|f.data.len() as i64))
            .bind(file.as_ref().map(|f|&f.data)).bind(file.as_ref().map(|f|&f.mime)).bind(file.as_ref().map(|f|&f.name)).fetch_one(&mut *ctx.db).await?;
        sqlx::query("UPDATE tickets SET updated_at=now(),status=CASE WHEN $2 THEN 'answered' ELSE 'open' END,last_staff_at=CASE WHEN $2 THEN now() ELSE last_staff_at END,last_customer_at=CASE WHEN $2 THEN last_customer_at ELSE now() END WHERE id=$1")
            .bind(id).bind(staff).execute(&mut *ctx.db).await?;
        if r.op != TicketResolve {
            actions::queue_job(
                ctx,
                "notify",
                if staff {
                    "ticket_reply"
                } else {
                    "ticket_new_message"
                },
                json!({"ticket_id":id,"message_id":msg}),
                None,
            )
            .await?;
            if r.op == TicketFile {
                let mut ticket:Value=sqlx::query_scalar(&format!("SELECT row_to_json(v) FROM (SELECT {COLUMNS},{WAIT} AS awaiting FROM tickets t WHERE t.id=$1)v")).bind(id).fetch_one(&mut *ctx.db).await?;
                timestamps::row(&mut ticket);
                return Ok(json!({"id":msg,"ticket":ticket}));
            }
            return Ok(if r.op == TicketOpen {
                json!({"id":id})
            } else {
                json!({"ok":true})
            });
        }
        final_message = Some(msg);
    }
    let epoch:i64=sqlx::query_scalar("UPDATE tickets SET status='closed',closed_at=now(),updated_at=now() WHERE id=$1 RETURNING floor(extract(epoch from updated_at))::bigint").bind(id).fetch_one(&mut *ctx.db).await?;
    if own.is_none() {
        let mut payload = json!({"ticket_id":id,"customer_id":customer,"subject":subject});
        let (action, key, after) = if let Some(msg) = final_message {
            payload["decision_message_id"] = json!(msg);
            (
                if duplicate.is_some() {
                    "ticket.duplicate"
                } else {
                    "ticket.reject"
                },
                format!("ticket:decision:{msg}"),
                Some(json!({"message_id":msg,"duplicate_of":duplicate})),
            )
        } else {
            ("ticket.close", format!("ticket:{id}:closed:{epoch}"), None)
        };
        ctx.audit(action, "ticket", Some(id), None, after).await?;
        actions::queue_job(ctx, "notify", "ticket_closed", payload, Some(&key)).await?;
    }
    Ok(json!({"ok":true}))
}
