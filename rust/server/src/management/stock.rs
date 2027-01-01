//! Ready-made stock. Payloads never enter SQL logs or audit snapshots in clear text.
use super::*;
mod import;
pub(super) mod manual;
use base64::{Engine, engine::general_purpose::URL_SAFE};
use fernet::Fernet;
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use zeroize::Zeroizing;

const ENVELOPE: &str = "PAURU-STOCK-V1\n";
const STORAGE_LIMIT: i64 = 10 * 1024 * 1024 * 1024;
fn cipher() -> Result<Fernet> {
    secret_cipher(b"stock")
}
pub(crate) fn secret_cipher(purpose: &[u8]) -> Result<Fernet> {
    let master = Zeroizing::new(std::env::var("MASTER_KEY").map_err(|_| Failure::Unavailable)?);
    if master.chars().count() < 32 {
        return Err(Failure::Unavailable);
    }
    let mut key = Zeroizing::new([0u8; 32]);
    Hkdf::<Sha256>::new(Some(b"paurubot/secretbox/v1"), master.as_bytes())
        .expand(purpose, key.as_mut())
        .map_err(|_| Failure::Unavailable)?;
    let encoded = Zeroizing::new(URL_SAFE.encode(*key));
    Fernet::new(&encoded).ok_or(Failure::Unavailable)
}

#[derive(serde::Deserialize, serde::Serialize)]
pub(crate) struct Part {
    #[serde(default)]
    pub(crate) text: String,
    #[serde(default)]
    pub(crate) as_file: bool,
    pub(crate) filename: Option<String>,
    pub(crate) data: Option<String>,
    pub(crate) subscription_url: Option<String>,
}
pub(crate) fn customer_parts(token: &str) -> Option<Vec<Part>> {
    let raw = Zeroizing::new(cipher().ok()?.decrypt(token).ok()?);
    let value = std::str::from_utf8(&raw).ok()?;
    if let Some(data) = value.strip_prefix(ENVELOPE) {
        serde_json::from_str(data).ok()
    } else {
        Some(vec![Part {
            text: value.to_owned(),
            as_file: false,
            filename: None,
            data: None,
            subscription_url: None,
        }])
    }
}
fn display(raw: String) -> Result<String> {
    let Some(envelope) = raw.strip_prefix(ENVELOPE) else {
        return Ok(raw);
    };
    let parts: Vec<Part> = serde_json::from_str(envelope).map_err(|_| Failure::Unavailable)?;
    let mut out = Vec::new();
    for p in parts {
        let mut text = if p.data.is_some() {
            format!("[file: {}]", p.filename.ok_or(Failure::Unavailable)?)
        } else {
            p.text
        };
        if let Some(url) = p.subscription_url.filter(|s| !s.is_empty()) {
            text.push('\n');
            text.push_str(&url)
        }
        out.push(text)
    }
    Ok(out.join("\n\n"))
}
fn decrypt(key: &Fernet, token: &str) -> Result<String> {
    let bytes = key.decrypt(token).map_err(|_| Failure::Unavailable)?;
    display(String::from_utf8(bytes).map_err(|_| Failure::Unavailable)?)
}
fn preview(s: &str) -> String {
    let n = s.chars().count();
    if n <= 32 {
        return s.to_owned();
    }
    s.chars()
        .take(24)
        .chain(std::iter::once('…'))
        .chain(s.chars().skip(n - 6))
        .collect()
}

async fn add(c: &mut Context<'_>, plan: i64, v: &Value) -> Result<Value> {
    let text = v["text"]
        .as_str()
        .filter(|s| !s.is_empty() && s.chars().count() <= 2_000_000)
        .ok_or(Failure::Invalid(vec!["text"]))?;
    let note = if v["note"].is_null() {
        None
    } else {
        Some(
            v["note"]
                .as_str()
                .filter(|s| s.chars().count() <= 128)
                .ok_or(Failure::Invalid(vec!["note"]))?,
        )
        .filter(|s| !s.is_empty())
    };
    let items = pauru_core::fulfillment::stock(text);
    if items.len() > 2000 {
        return Err(Failure::Rule("stock_too_many"));
    }
    let mut too_long = 0;
    let mut entries = Vec::new();
    for item in items {
        if item.chars().count() > 8000 {
            too_long += 1;
            continue;
        }
        if item.starts_with(ENVELOPE) {
            return Err(Failure::Rule("invalid_stock_payload"));
        }
        entries.push(Entry {
            identity: item.clone(),
            payload: item,
            name: None,
            count: 1,
        });
    }
    let (added, duplicates) = insert(c, plan, entries, note).await?;
    let out = json!({"added":added,"duplicates":duplicates,"too_long":too_long});
    c.audit("stock.add", "plan", Some(plan), None, Some(out.clone()))
        .await?;
    Ok(out)
}

struct Entry {
    identity: String,
    payload: String,
    name: Option<String>,
    count: usize,
}
async fn insert(
    c: &mut Context<'_>,
    plan: i64,
    entries: Vec<Entry>,
    note: Option<&str>,
) -> Result<(u64, usize)> {
    let key = cipher()?;
    let mut duplicates = 0;
    let mut seen = HashSet::new();
    let mut batch = Vec::new();
    for entry in entries {
        let digest = format!(
            "{:x}",
            Sha256::digest(format!("{}:{}", c.shop, entry.identity))
        );
        if !seen.insert(digest.clone()) {
            duplicates += 1;
            continue;
        }
        batch.push((digest, entry))
    }
    // Touch the shop row to serialize quota checks even with repeatable-read snapshots.
    sqlx::query("UPDATE shops SET id=id WHERE id=$1")
        .bind(c.shop)
        .execute(&mut *c.db)
        .await?;
    let mut used:i64=sqlx::query_scalar("SELECT coalesce(sum(coalesce(nullif(content_bytes,0),length(payload_enc))),0)::bigint FROM stock_items WHERE shop_id=$1").bind(c.shop).fetch_one(&mut *c.db).await?;
    let digests = seen.into_iter().collect::<Vec<_>>();
    let existing: HashSet<String> = sqlx::query_scalar(
        "SELECT digest::text FROM stock_items WHERE shop_id=$1 AND digest=ANY($2::text[])",
    )
    .bind(c.shop)
    .bind(digests)
    .fetch_all(&mut *c.db)
    .await?
    .into_iter()
    .collect();
    let mut rows = Vec::new();
    for (digest, entry) in batch {
        if existing.contains(&digest) {
            duplicates += 1;
            continue;
        }
        let enc = key.encrypt(entry.payload.as_bytes());
        used += enc.len() as i64;
        if used > STORAGE_LIMIT {
            return Err(Failure::Rule("stock_storage_full"));
        }
        rows.push(json!({"digest":digest,"payload":enc,"name":entry.name,"parts":entry.count}));
    }
    let added=sqlx::query("INSERT INTO stock_items(shop_id,plan_id,digest,payload_enc,content_bytes,name,part_count,note,status,created_at)
 SELECT $1,$2,digest,payload,octet_length(payload),name,parts,$4,'available',now() FROM jsonb_to_recordset($3::jsonb) AS t(digest text,payload text,name text,parts integer)")
 .bind(c.shop).bind(plan).bind(Value::Array(rows)).bind(note).execute(&mut *c.db).await?.rows_affected();
    Ok((added, duplicates))
}
async fn list(c: &mut Context<'_>, plan: i64, status: Option<&str>) -> Result<Value> {
    let filter = status.filter(|s| matches!(*s, "available" | "reserved" | "sold" | "disabled"));
    let counts:Value=sqlx::query_scalar("SELECT jsonb_build_object('available',count(*) FILTER(WHERE status='available'),'reserved',count(*) FILTER(WHERE status='reserved'),
 'sold',count(*) FILTER(WHERE status='sold'),'disabled',count(*) FILTER(WHERE status='disabled')) FROM stock_items WHERE shop_id=$1 AND plan_id=$2").bind(c.shop).bind(plan).fetch_one(&mut *c.db).await?;
    let mut items = Vec::new();
    let mut before = i64::MAX;
    let key = cipher()?;
    // Bound the amount of encrypted attachment data buffered at once.
    while items.len() < 200 {
        let rows:Vec<(Value,String)>=sqlx::query_as("SELECT jsonb_build_object('id',s.id,'status',s.status,'note',s.note,'created_at',s.created_at,'sold_at',s.sold_at,
 'customer_id',s.customer_id,'order_id',s.order_id,'customer',coalesce('@'||nullif(c.username,''),
 nullif(trim(c.first_name),'')||' · '||ref,ref)),s.payload_enc
 FROM stock_items s LEFT JOIN (SELECT id,shop_id,username,first_name,CASE WHEN telegram_id>0 THEN telegram_id::text ELSE '#'||id END ref FROM customers)c ON c.id=s.customer_id AND c.shop_id=s.shop_id
 WHERE s.shop_id=$1 AND s.plan_id=$2 AND ($3::text IS NULL OR s.status=$3) AND s.id<$4 ORDER BY s.id DESC LIMIT 10")
 .bind(c.shop).bind(plan).bind(filter).bind(before).fetch_all(&mut *c.db).await?;
        let done = rows.len() < 10;
        for (mut row, token) in rows {
            before = row["id"].as_i64().ok_or(Failure::Unavailable)?;
            row["preview"] = json!(preview(&decrypt(&key, &token)?));
            timestamps::row(&mut row);
            items.push(row);
        }
        if done {
            break;
        }
    }
    Ok(json!({"counts":counts,"items":items}))
}
pub(super) async fn execute(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let id = r.id.ok_or(Failure::NotFound)?;
    match r.op {
        ListStock | AddStock => {
            let delivery: String =
                sqlx::query_scalar("SELECT delivery FROM plans WHERE shop_id=$1 AND id=$2")
                    .bind(c.shop)
                    .bind(id)
                    .fetch_optional(&mut *c.db)
                    .await?
                    .ok_or(Failure::NotFound)?;
            if delivery != "stock" {
                return Err(Failure::Conflict("not_a_stock_plan"));
            }
            if r.op == ListStock {
                list(c, id, r.status).await
            } else {
                add(c, id, r.body).await
            }
        }
        ShowStock | StockContent => {
            let (status, token): (String, String) = sqlx::query_as(
                "SELECT status,payload_enc FROM stock_items WHERE shop_id=$1 AND id=$2",
            )
            .bind(c.shop)
            .bind(id)
            .fetch_optional(&mut *c.db)
            .await?
            .ok_or(Failure::NotFound)?;
            let raw = String::from_utf8(
                cipher()?
                    .decrypt(&token)
                    .map_err(|_| Failure::Unavailable)?,
            )
            .map_err(|_| Failure::Unavailable)?;
            c.audit("stock.view", "stock", Some(id), None, None).await?;
            if r.op == StockContent {
                let parts: Vec<Part> = if let Some(value) = raw.strip_prefix(ENVELOPE) {
                    serde_json::from_str(value).map_err(|_| Failure::Unavailable)?
                } else {
                    vec![Part {
                        text: raw,
                        filename: None,
                        data: None,
                        subscription_url: None,
                        as_file: false,
                    }]
                };
                return Ok(json!({"id":id,"parts":parts}));
            }
            Ok(json!({"id":id,"status":status,"payload":display(raw)?}))
        }
        DeleteStock => {
            let used:bool=sqlx::query_scalar("SELECT status='sold' OR order_id IS NOT NULL FROM stock_items WHERE shop_id=$1 AND id=$2 FOR UPDATE").bind(c.shop).bind(id).fetch_optional(&mut *c.db).await?.ok_or(Failure::NotFound)?;
            if used {
                return Err(Failure::Conflict("stock_sold"));
            }
            sqlx::query("DELETE FROM stock_items WHERE shop_id=$1 AND id=$2")
                .bind(c.shop)
                .bind(id)
                .execute(&mut *c.db)
                .await?;
            c.audit("stock.delete", "stock", Some(id), None, None)
                .await?;
            Ok(json!({"ok":true}))
        }
        _ => unreachable!(),
    }
}

#[test]
fn attachments_and_unicode() {
    let shown=display(format!("{ENVELOPE}{}",json!([{"text":"سلام"},{"data":"QQ==","filename":"x.conf","subscription_url":"https://example.test"}]))).ok();
    assert_eq!(
        shown.as_deref(),
        Some("سلام\n\n[file: x.conf]\nhttps://example.test")
    );
    assert_eq!(
        preview(&"س".repeat(34)),
        format!("{}…{}", "س".repeat(24), "س".repeat(6))
    );
}
