//! Shop inbox. Publishing does not send Telegram messages.
use super::*;
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Publication {
    request_key: String,
    title: String,
    text: String,
    kind: String,
    starts_at: Option<String>,
    expires_at: Option<String>,
}
fn invalid(key: &'static str) -> Failure {
    Failure::Invalid(vec![key])
}
fn uuid(raw: &str) -> Result<String> {
    let s = raw.trim();
    if s.len() == 36 && ![8, 13, 18, 23].iter().all(|i| s.as_bytes()[*i] == b'-') {
        return Err(invalid("request_key"));
    }
    let hex = s.replace('-', "").to_ascii_lowercase();
    if !matches!(s.len(), 32 | 36) || hex.len() != 32 || !hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(invalid("request_key"));
    }
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}
pub(super) async fn date(c: &mut Context<'_>, k: &'static str, raw: Option<&str>) -> Result<Value> {
    let Some(raw) = raw else {
        return Ok(Value::Null);
    };
    if !raw.is_ascii()
        || !(17..=40).contains(&raw.len())
        || !raw
            .bytes()
            .all(|b| b.is_ascii_digit() || b"TtZz:. +-".contains(&b))
        || !matches!(raw.as_bytes()[10], b'T' | b't' | b' ')
        || !(raw.ends_with(['Z', 'z']) || raw[11..].contains(['+', '-']))
    {
        return Err(invalid(k));
    }
    let mut v=sqlx::query_scalar::<_,Value>("SELECT jsonb_build_object('starts_at',$1::text::timestamptz) WHERE pg_input_is_valid($1,'timestamptz')").bind(raw).fetch_optional(&mut *c.db).await.map_err(|_|invalid(k))?.ok_or_else(||invalid(k))?;
    timestamps::row(&mut v);
    Ok(v["starts_at"].take())
}
const VIEW: &str = "SELECT id,title,text,kind,starts_at,expires_at,revoked_at,NULL AS seen_at,NULL AS read_at FROM announcements WHERE shop_id=$1";
async fn publish(c: &mut Context<'_>, b: &Value) -> Result<i64> {
    let body: Publication = serde_json::from_value(b.clone()).map_err(|_| invalid("body"))?;
    let key = uuid(&body.request_key)?;
    let (title, text, kind) = (body.title.trim(), body.text.trim(), body.kind.as_str());
    if !matches!(kind, "operational" | "marketing") {
        return Err(invalid("kind"));
    }
    for (name, v, n) in [("title", title, 128), ("text", text, 4096)] {
        if !(1..=n).contains(&v.chars().count()) || v.contains('\0') {
            return Err(invalid(name));
        }
    }
    let start = date(c, "starts_at", body.starts_at.as_deref()).await?;
    let end = date(c, "expires_at", body.expires_at.as_deref()).await?;
    // Match json.dumps(sort_keys=True, ensure_ascii=False), including its separators.
    let canonical = format!(
        r#"{{"expires_at": {end}, "kind": {}, "starts_at": {start}, "text": {}, "title": {}}}"#,
        json!(kind),
        json!(text),
        json!(title)
    );
    let hash = format!("{:x}", Sha256::digest(canonical.as_bytes()));
    if let Some((id, old)) = sqlx::query_as::<_, (i64, String)>(
        "SELECT id,fingerprint FROM announcements WHERE shop_id=$1 AND request_key=$2",
    )
    .bind(c.shop)
    .bind(&key)
    .fetch_optional(&mut *c.db)
    .await?
    {
        return if old == hash {
            Ok(id)
        } else {
            Err(Failure::Conflict("announcement_conflict"))
        };
    }
    let (id,mut meta)=sqlx::query_as::<_,(i64,Value)>("INSERT INTO announcements(shop_id,created_by_staff_id,request_key,fingerprint,title,text,kind,starts_at,expires_at,created_at)
 SELECT $1,$2,$3,$4,$5,$6,$7,COALESCE($8::text::timestamptz,now()),$9::text::timestamptz,now()
 WHERE $9::text IS NULL OR $9::text::timestamptz>COALESCE($8::text::timestamptz,now())
 RETURNING id,jsonb_build_object('kind',kind,'starts_at',starts_at)").bind(c.shop).bind(c.staff).bind(key).bind(hash).bind(title).bind(text).bind(kind).bind(start.as_str()).bind(end.as_str()).fetch_optional(&mut *c.db).await.map_err(|e|if e.as_database_error().is_some_and(|e|e.is_unique_violation()){Failure::Conflict("announcement_conflict")}else{Failure::Unavailable})?.ok_or_else(||if start.is_null(){Failure::Conflict("announcement_window")}else{invalid("expires_at")})?;
    timestamps::row(&mut meta);
    c.audit(
        "announcement.publish",
        "announcement",
        Some(id),
        None,
        Some(meta),
    )
    .await?;
    Ok(id)
}
pub(super) async fn execute(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    if r.op == Announcements {
        let sql = format!(
            "SELECT to_jsonb(t) FROM ({VIEW} AND ($2::bigint=0 OR id<$2) ORDER BY id DESC LIMIT $3) t"
        );
        let mut items = sqlx::query_scalar::<_, Value>(&sql)
            .bind(c.shop)
            .bind(r.offset)
            .bind(r.limit + 1)
            .fetch_all(&mut *c.db)
            .await?;
        let more = items.len() > r.limit as usize;
        items.truncate(r.limit as usize);
        for v in &mut items {
            timestamps::row(v)
        }
        let next = items.last().filter(|_| more).map(|v| &v["id"]);
        return Ok(json!({"items":items,"next_before":next}));
    }
    let id = if r.op == Publish {
        publish(c, r.body).await?
    } else {
        let id = r.id.filter(|n| *n > 0).ok_or_else(|| invalid("row_id"))?;
        if sqlx::query("UPDATE announcements SET revoked_at=now() WHERE shop_id=$1 AND id=$2 AND revoked_at IS NULL").bind(c.shop).bind(id).execute(&mut *c.db).await?.rows_affected()==1{
 c.audit("announcement.revoke","announcement",Some(id),None,None).await?;
 }
        id
    };
    let sql = format!("SELECT to_jsonb(t) FROM ({VIEW} AND id=$2) t");
    let mut item = sqlx::query_scalar::<_, Value>(&sql)
        .bind(c.shop)
        .bind(id)
        .fetch_optional(&mut *c.db)
        .await?
        .ok_or(Failure::NotFound)?;
    timestamps::row(&mut item);
    Ok(json!({"item":item}))
}
