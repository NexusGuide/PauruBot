use super::*;
const VIEW: &str = "json_build_object('id',id,'subject',subject,'status',status,'department_id',department_id,'created_at',created_at,'updated_at',updated_at,'service_id',service_id,'service_context',service_context)";
fn number(q: &HashMap<String, String>, key: &str, min: i64) -> Result<Option<i64>> {
    q.get(key)
        .map(|s| s.parse::<i64>().ok().filter(|n| *n >= min).ok_or(BAD))
        .transpose()
}
pub(super) async fn list(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    a: &Account,
    q: &HashMap<String, String>,
) -> Result<Value> {
    let before = number(q, "before", 1)?;
    let desk = number(q, "department_id", 0)?;
    let status = q.get("status").map(String::as_str);
    if !matches!(status, None | Some("open" | "answered" | "closed")) {
        return Err(BAD);
    }
    let mut rows:Vec<Value>=sqlx::query_scalar(&format!("SELECT {VIEW} FROM tickets WHERE shop_id=$1 AND customer_id=$2
 AND ($3::bigint IS NULL OR id<$3) AND ($4::text IS NULL OR status=$4)
 AND ($5::bigint IS NULL OR ($5=0 AND department_id IS NULL) OR ($5>0 AND department_id IN(SELECT id FROM ticket_departments WHERE id=$5 AND shop_id=$1)))
 ORDER BY id DESC LIMIT 21")).bind(shop).bind(a.id).bind(before).bind(status).bind(desk).fetch_all(&mut **tx).await?;
    let next = (rows.len() > 20).then(|| rows[19]["id"].clone());
    rows.truncate(20);
    let desks:Vec<(bool,Value)>=sqlx::query_as("SELECT is_active,json_build_object('id',id,'title',title) FROM ticket_departments WHERE shop_id=$1 AND (is_active OR id IN(SELECT department_id FROM tickets WHERE shop_id=$1 AND customer_id=$2)) ORDER BY sort,id").bind(shop).bind(a.id).fetch_all(&mut **tx).await?;
    let cfg = &a.settings;
    Ok(crate::timestamps::normalize(
        json!({"items":rows,"next_before":next,"intake":cfg["ticket_intake"].as_bool().unwrap_or(true),"body_max":cfg["ticket_body_max"].as_i64().unwrap_or(3500),"departments":desks.iter().filter(|d|d.0).map(|d|&d.1).collect::<Vec<_>>(),"filter_departments":desks.iter().map(|d|&d.1).collect::<Vec<_>>() }),
    ))
}
pub(super) async fn detail(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    a: &Account,
    id: i64,
    q: &HashMap<String, String>,
) -> Result<Value> {
    let before = number(q, "before", 1)?;
    let cfg = &a.settings;
    let days = cfg["ticket_reopen_days"].as_i64().unwrap_or(0);
    let (ticket,reopen):(Value,bool)=sqlx::query_as(&format!("SELECT {VIEW},coalesce(status='closed' AND $4::bigint BETWEEN 1 AND 90 AND now()<closed_at+($4*interval '1 day'),false) FROM tickets WHERE shop_id=$1 AND customer_id=$2 AND id=$3")).bind(shop).bind(a.id).bind(id).bind(if (1..=90).contains(&days){days}else{0}).fetch_optional(&mut **tx).await?.ok_or(Fail(404,"ticket_not_found"))?;
    let mut rows:Vec<Value>=sqlx::query_scalar("SELECT json_build_object('id',id,'from',CASE WHEN author_type='customer' THEN 'me' ELSE 'support' END,'text',text,'has_attachment',coalesce(attachment_file_id,'')<>'' OR coalesce(attachment_size,0)<>0,'attachment_expired',attachment_expired,'created_at',created_at,'reaction',CASE WHEN author_type='staff' THEN reaction END) FROM ticket_messages WHERE ticket_id=$1 AND NOT is_internal AND ($2::bigint IS NULL OR id<$2) ORDER BY id DESC LIMIT 101").bind(id).bind(before).fetch_all(&mut **tx).await?;
    let next = (rows.len() > 100).then(|| rows[99]["id"].clone());
    rows.truncate(100);
    rows.reverse();
    Ok(crate::timestamps::normalize(
        json!({"ticket":ticket,"next_before":next,"can_reopen":reopen,"files_enabled":cfg["ticket_files_enabled"].as_bool().unwrap_or(true),"file_mb":cfg["ticket_file_mb"].as_i64().unwrap_or(4).min(4),"body_max":cfg["ticket_body_max"].as_i64().unwrap_or(3500),"messages":rows}),
    ))
}
pub(super) async fn change(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    customer: i64,
    id: i64,
    message: Option<i64>,
    body: Bytes,
) -> Result<Value> {
    let closed:bool=sqlx::query_scalar("SELECT status='closed' FROM tickets WHERE shop_id=$1 AND customer_id=$2 AND id=$3 FOR UPDATE").bind(shop).bind(customer).bind(id).fetch_optional(&mut **tx).await?.ok_or(Fail(404,"ticket_not_found"))?;
    if let Some(mid) = message {
        let data: Value = serde_json::from_slice(&body).map_err(|_| BAD)?;
        let reaction = data
            .get("reaction")
            .filter(|_| data.as_object().is_some_and(|o| o.len() == 1))
            .ok_or(BAD)?;
        if !reaction.is_null() && !matches!(reaction.as_str(), Some("up" | "down")) {
            return Err(BAD);
        }
        return sqlx::query_scalar("UPDATE ticket_messages SET reaction=$3 WHERE ticket_id=$1 AND id=$2 AND NOT is_internal AND author_type='staff' RETURNING json_build_object('id',id,'reaction',reaction)").bind(id).bind(mid).bind(reaction.as_str()).fetch_optional(&mut **tx).await?.ok_or(Fail(404,"message_not_found"));
    }
    if !closed {
        sqlx::query(
            "UPDATE tickets SET status='closed',closed_at=now(),updated_at=now() WHERE id=$1",
        )
        .bind(id)
        .execute(&mut **tx)
        .await?;
    }
    let ticket: Value = sqlx::query_scalar(&format!("SELECT {VIEW} FROM tickets WHERE id=$1"))
        .bind(id)
        .fetch_one(&mut **tx)
        .await?;
    Ok(crate::timestamps::normalize(json!({"ticket":ticket})))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Submission {
    subject: Option<String>,
    text: String,
    request_key: Option<String>,
    department_id: Option<i64>,
    service_id: Option<i64>,
}

impl Submission {
    fn parse(body: &[u8], opening: bool) -> Result<Self> {
        let raw: Value = serde_json::from_slice(body).map_err(|_| BAD)?;
        if !opening
            && ["subject", "department_id", "service_id"]
                .iter()
                .any(|k| raw.get(k).is_some())
        {
            return Err(BAD);
        }
        let mut data: Self = serde_json::from_value(raw).map_err(|_| BAD)?;
        data.text = data.text.trim().to_owned();
        if !(1..=4000).contains(&data.text.chars().count())
            || data.department_id.is_some_and(|id| id < 1)
            || data.service_id.is_some_and(|id| id < 1)
        {
            return Err(BAD);
        }
        if opening {
            let subject = data.subject.as_mut().ok_or(BAD)?;
            *subject = subject.trim().to_owned();
            if !(1..=128).contains(&subject.chars().count()) {
                return Err(BAD);
            }
        }
        if let Some(key) = data.request_key.as_mut() {
            *key = key.trim().to_owned();
            if !(16..=64).contains(&key.len())
                || !key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            {
                return Err(BAD);
            }
        }
        Ok(data)
    }
    fn digest(&self) -> String {
        use sha2::{Digest, Sha256};
        // Preserve json.dumps(sort_keys=True, ensure_ascii=False) separators across runtimes.
        let payload = match &self.subject {
            Some(s) => format!(
                r#"{{"department_id": {}, "service_id": {}, "subject": {}, "text": {}}}"#,
                json!(self.department_id),
                json!(self.service_id),
                json!(s),
                json!(self.text)
            ),
            None => format!(r#"{{"text": {}}}"#, json!(self.text)),
        };
        format!("{:x}", Sha256::digest(payload))
    }
}

async fn view(tx: &mut Transaction<'_, Postgres>, id: i64) -> Result<Value> {
    let ticket: Value = sqlx::query_scalar(&format!("SELECT {VIEW} FROM tickets WHERE id=$1"))
        .bind(id)
        .fetch_one(&mut **tx)
        .await?;
    Ok(crate::timestamps::normalize(json!({"ticket":ticket})))
}

pub(super) async fn submit(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    a: &Account,
    reply: Option<i64>,
    body: Bytes,
    upload: Option<&HeaderMap>,
) -> Result<Value> {
    use pauru_server::queue::{Job, enqueue};
    let (data, digest, mime) = if let Some(h) = upload {
        let (key, mime, digest) = media::parameters(h, &body)?;
        (
            Submission {
                subject: None,
                text: String::new(),
                request_key: Some(key),
                department_id: None,
                service_id: None,
            },
            digest,
            Some(mime),
        )
    } else {
        let data = Submission::parse(&body, reply.is_none())?;
        let digest = data.digest();
        (data, digest, None)
    };
    let cfg = &a.settings;
    let code = if reply.is_some() { 409 } else { 400 };
    sqlx::query("SELECT id FROM customers WHERE shop_id=$1 AND id=$2 FOR UPDATE")
        .bind(shop)
        .bind(a.id)
        .fetch_one(&mut **tx)
        .await?;
    let days = cfg["ticket_reopen_days"].as_i64().unwrap_or(0);
    let (closed, reopen) = if let Some(id) = reply {
        sqlx::query_as::<_,(bool,bool)>("SELECT status='closed',coalesce($4::bigint BETWEEN 1 AND 90 AND now()<closed_at+($4*interval '1 day'),false) FROM tickets WHERE id=$1 AND customer_id=$2 AND shop_id=$3 FOR UPDATE").bind(id).bind(a.id).bind(shop).bind(if (1..=90).contains(&days){days}else{0}).fetch_optional(&mut **tx).await?.ok_or(Fail(404,"ticket_not_found"))?
    } else {
        (false, false)
    };
    if let Some(key) = &data.request_key {
        let previous: Option<(i64, Option<String>)> = if let Some(id) = reply {
            sqlx::query_as("SELECT id::bigint,request_hash FROM ticket_messages WHERE ticket_id=$1 AND author_type='customer' AND author_id=$2 AND request_key=$3").bind(id).bind(a.id).bind(key).fetch_optional(&mut **tx).await?
        } else {
            sqlx::query_as("SELECT id::bigint,request_hash FROM tickets WHERE shop_id=$1 AND customer_id=$2 AND request_key=$3").bind(shop).bind(a.id).bind(key).fetch_optional(&mut **tx).await?
        };
        if let Some((id, old)) = previous {
            if old.as_ref() != Some(&digest) {
                return Err(Fail(409, "ticket_request_conflict"));
            }
            let mut response = view(tx, reply.unwrap_or(id)).await?;
            if upload.is_some() {
                response["message_id"] = json!(id);
            }
            return Ok(response);
        }
    }
    let context = if let Some(service) = data.service_id {
        let mut value:Value=sqlx::query_scalar("SELECT json_build_object('id',id,'status',status,'used_bytes',used_bytes,'data_limit',data_limit,'expire_at',expire_at,'online_at',online_at,'synced_at',synced_at,'checked','stored','panel_down',false) FROM services WHERE shop_id=$1 AND customer_id=$2 AND id=$3 AND status<>'deleted'").bind(shop).bind(a.id).bind(service).fetch_optional(&mut **tx).await?.ok_or(Fail(404,"service_not_found"))?;
        crate::timestamps::row(&mut value);
        Some(value)
    } else {
        None
    };
    if reply.is_none() && cfg["ticket_intake"] == false {
        return Err(Fail(code, "ticket_intake_paused"));
    }
    if data.text.chars().count() as i64 > cfg["ticket_body_max"].as_i64().unwrap_or(3500) {
        return Err(Fail(code, "ticket_body_long"));
    }
    if upload.is_some() {
        if closed && !reopen {
            return Err(Fail(409, "ticket_closed"));
        }
        if cfg["ticket_files_enabled"] == false {
            return Err(Fail(400, "ticket_files_disabled"));
        }
        if body.len() as i64 > cfg["ticket_file_mb"].as_i64().unwrap_or(4).clamp(0, 4) * 1024 * 1024
        {
            return Err(Fail(400, "ticket_file_too_large"));
        }
    }
    let limit = cfg["ticket_message_limit"].as_i64().unwrap_or(0);
    if limit > 0 {
        let count:i64=sqlx::query_scalar("SELECT count(*) FROM ticket_messages m JOIN tickets t ON t.id=m.ticket_id WHERE t.shop_id=$1 AND t.customer_id=$2 AND m.author_type='customer' AND m.created_at>=now()-($3::bigint*interval '1 minute')").bind(shop).bind(a.id).bind(cfg["ticket_window_minutes"].as_i64().unwrap_or(10)).fetch_one(&mut **tx).await?;
        if count >= limit {
            return Err(Fail(
                if upload.is_some() { 400 } else { code },
                "ticket_rate_limited",
            ));
        }
    }
    if closed && !reopen {
        return Err(Fail(code, "ticket_closed"));
    }
    if reply.is_none() {
        let enabled:bool=sqlx::query_scalar("SELECT parent_id IS NULL OR coalesce(
 (SELECT (value->>'tickets')::boolean FROM shop_settings WHERE shop_id=s.id AND key='child_bot_features' AND jsonb_typeof(value::jsonb->'tickets')='boolean'),
 (SELECT (value->>'tickets')::boolean FROM shop_settings WHERE shop_id=s.parent_id AND key='child_bot_default_features' AND jsonb_typeof(value::jsonb->'tickets')='boolean'),true) FROM shops s WHERE id=$1").bind(shop).fetch_one(&mut **tx).await?;
        if !enabled {
            return Err(Fail(code, "feature_locked_by_parent"));
        }
    }
    let file = if let Some(mime) = mime {
        let file = media::validate(body, mime).await?;
        media::quota(tx, shop, a.id, reply.ok_or(BAD)?, file.data.len() as i64).await?;
        Some(file)
    } else {
        None
    };
    if reply.is_none() || closed {
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM tickets WHERE customer_id=$1 AND status<>'closed'",
        )
        .bind(a.id)
        .fetch_one(&mut **tx)
        .await?;
        if count >= cfg["ticket_open_limit"].as_i64().unwrap_or(3) {
            return Err(Fail(code, "ticket_limit"));
        }
    }
    let id = if let Some(id) = reply {
        sqlx::query("UPDATE tickets SET status='open',closed_at=NULL,updated_at=now(),last_customer_at=now() WHERE id=$1").bind(id).execute(&mut **tx).await?;
        id
    } else {
        if let Some(desk) = data.department_id {
            let valid:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM ticket_departments WHERE id=$1 AND shop_id=$2 AND is_active)").bind(desk).bind(shop).fetch_one(&mut **tx).await?;
            if !valid {
                return Err(Fail(code, "ticket_department_unknown"));
            }
        }
        sqlx::query_scalar("INSERT INTO tickets(shop_id,customer_id,subject,status,source,department_id,service_id,service_context,request_key,request_hash,last_customer_at,created_at,updated_at) VALUES($1,$2,$3,'open','webapp',$4,$5,$6,$7,$8,now(),now(),now()) RETURNING id::bigint").bind(shop).bind(a.id).bind(data.subject).bind(data.department_id).bind(data.service_id).bind(context).bind(&data.request_key).bind(&digest).fetch_one(&mut **tx).await?
    };
    let message: i64 = if let Some(file) = file {
        sqlx::query_scalar("INSERT INTO ticket_messages(ticket_id,author_type,author_id,request_key,request_hash,created_at,attachment_kind,attachment_size,attachment_data,attachment_mime,attachment_name) VALUES($1,'customer',$2,$3,$4,now(),$5,$6,$7,$8,$9) RETURNING id::bigint")
        .bind(id).bind(a.id).bind(data.request_key).bind(digest).bind(if file.mime.starts_with("image/"){"photo"}else{"document"}).bind(file.data.len() as i32).bind(file.data).bind(file.mime).bind(file.name).fetch_one(&mut **tx).await?
    } else {
        sqlx::query_scalar("INSERT INTO ticket_messages(ticket_id,author_type,author_id,text,request_key,request_hash,created_at) VALUES($1,'customer',$2,$3,$4,$5,now()) RETURNING id::bigint").bind(id).bind(a.id).bind(data.text).bind(reply.and(data.request_key)).bind(reply.map(|_|digest)).fetch_one(&mut **tx).await?
    };
    enqueue(
        tx,
        Job {
            shop: Some(shop),
            queue: "notify",
            kind: "ticket_new_message",
            payload: &json!({"ticket_id":id,"message_id":message}),
            dedupe: None,
            maximum: 8,
            delay_seconds: 0.,
        },
        None,
    )
    .await?;
    let mut response = view(tx, id).await?;
    if upload.is_some() {
        response["message_id"] = json!(message);
    }
    Ok(response)
}
