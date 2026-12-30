use super::*;

const VISIBLE:&str="a.shop_id=$1 AND a.revoked_at IS NULL AND a.starts_at<=now()
 AND (a.expires_at IS NULL OR a.expires_at>now())
 AND (a.kind<>'marketing' OR NOT (SELECT marketing_opt_out FROM customers WHERE id=$2 AND shop_id=$1))";
const PROJECTION:&str="SELECT json_build_object('id',a.id,'title',a.title,'text',a.text,'kind',a.kind,
 'starts_at',a.starts_at,'expires_at',a.expires_at,'revoked_at',a.revoked_at,'seen_at',r.seen_at,'read_at',r.read_at)
 FROM announcements a LEFT JOIN announcement_reads r ON r.announcement_id=a.id AND r.customer_id=$2";

pub(super) async fn list(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    q: &HashMap<String, String>,
) -> Result<Value> {
    let positive = |k: &str| {
        q.get(k)
            .map(|s| s.parse::<i64>().ok().filter(|n| *n > 0).ok_or(BAD))
            .transpose()
    };
    let before = positive("before")?;
    let limit = positive("limit")?.unwrap_or(20);
    if limit > 50 {
        return Err(BAD);
    }
    let unread = match q.get("unread").map(|v| v.to_ascii_lowercase()).as_deref() {
        None | Some("false" | "0" | "off" | "no" | "n" | "f") => false,
        Some("true" | "1" | "on" | "yes" | "y" | "t") => true,
        _ => return Err(BAD),
    };
    let mut items: Vec<Value> = sqlx::query_scalar(&format!(
        "{PROJECTION} WHERE {VISIBLE}
 AND ($3::bigint IS NULL OR a.id<$3) AND (NOT $4 OR r.read_at IS NULL) ORDER BY a.id DESC LIMIT $5"
    ))
    .bind(shop)
    .bind(id)
    .bind(before)
    .bind(unread)
    .bind(limit + 1)
    .fetch_all(&mut **tx)
    .await?;
    let limit = limit as usize;
    let next = (items.len() > limit).then(|| items[limit - 1]["id"].clone());
    items.truncate(limit);
    Ok(crate::timestamps::normalize(
        json!({"items":items,"next_before":next}),
    ))
}

pub(super) async fn mark(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    row: i64,
    body: Bytes,
) -> Result<Value> {
    let data: Value = serde_json::from_slice(&body).map_err(|_| BAD)?;
    if row <= 0 || data.as_object().map(|o| o.len()) != Some(1) {
        return Err(BAD);
    }
    let read = match data["action"].as_str() {
        Some("seen") => false,
        Some("read") => true,
        _ => return Err(BAD),
    };
    sqlx::query(&format!(
        "SELECT a.id FROM announcements a WHERE {VISIBLE} AND a.id=$3 FOR SHARE"
    ))
    .bind(shop)
    .bind(id)
    .bind(row)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(Fail(404, "announcement_not_found"))?;
    sqlx::query("INSERT INTO announcement_reads(announcement_id,customer_id,seen_at,read_at)
 VALUES($1,$2,now(),CASE WHEN $3 THEN now() END)
 ON CONFLICT(announcement_id,customer_id) DO UPDATE SET read_at=coalesce(announcement_reads.read_at,excluded.read_at)")
 .bind(row).bind(id).bind(read).execute(&mut **tx).await?;
    let mut item: Value =
        sqlx::query_scalar(&format!("{PROJECTION} WHERE a.shop_id=$1 AND a.id=$3"))
            .bind(shop)
            .bind(id)
            .bind(row)
            .fetch_one(&mut **tx)
            .await?;
    crate::timestamps::row(&mut item);
    Ok(json!({"item":item}))
}

pub(super) async fn note(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    service: i64,
    body: Option<Bytes>,
) -> Result<Value> {
    let missing = Fail(404, "service_not_found");
    if let Some(raw) = body {
        #[derive(serde::Deserialize)]
        struct Note {
            #[serde(default)]
            note: String,
        }
        let data: Note = serde_json::from_slice(&raw).map_err(|_| BAD)?;
        if data.note.chars().count() > 500 {
            return Err(BAD);
        }
        sqlx::query(
            "SELECT id FROM services WHERE shop_id=$1 AND customer_id=$2 AND id=$3 FOR UPDATE",
        )
        .bind(shop)
        .bind(id)
        .bind(service)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(missing)?;
        let previous:String=sqlx::query_scalar("INSERT INTO service_customer_notes AS n(shop_id,customer_id,service_id,note,previous_note,created_at,updated_at)
 VALUES($1,$2,$3,$4,'',now(),now()) ON CONFLICT(service_id) DO UPDATE SET
 previous_note=CASE WHEN n.customer_id=$2 AND n.shop_id=$1 THEN n.note ELSE '' END,
 customer_id=$2,shop_id=$1,note=excluded.note,updated_at=now() RETURNING previous_note")
 .bind(shop).bind(id).bind(service).bind(data.note.trim()).fetch_one(&mut **tx).await?;
        return Ok(json!({"service_id":service,"note":data.note.trim(),"previous_note":previous}));
    }
    let note: String = sqlx::query_scalar(
        "SELECT coalesce(n.note,'') FROM services s LEFT JOIN service_customer_notes n
 ON n.service_id=s.id AND n.shop_id=s.shop_id AND n.customer_id=s.customer_id
 WHERE s.shop_id=$1 AND s.customer_id=$2 AND s.id=$3",
    )
    .bind(shop)
    .bind(id)
    .bind(service)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(missing)?;
    Ok(json!({"service_id":service,"note":note}))
}
