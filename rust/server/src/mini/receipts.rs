use super::*;
use sha2::{Digest, Sha256};
use std::fmt::Write;

// Receipt revisions must remain identical across a rolling Python/Rust upgrade.
fn dump(v: &Value, out: &mut String) {
    match v {
        Value::Array(values) => {
            out.push('[');
            for (i, value) in values.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ")
                }
                dump(value, out)
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort_unstable();
            out.push('{');
            for (i, key) in keys.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ")
                }
                dump(&json!(key), out);
                out.push_str(": ");
                dump(&map[*key], out)
            }
            out.push('}');
        }
        Value::String(_) => {
            for ch in v.to_string().encode_utf16() {
                if ch >= 127 {
                    let _ = write!(out, "\\u{ch:04x}");
                } else {
                    out.push(ch as u8 as char)
                }
            }
        }
        Value::Number(n) if n.is_f64() => {
            let value = format!("{:?}", n.as_f64().unwrap_or_default());
            if let Some((mantissa, exponent)) = value.split_once('e') {
                let _ = write!(
                    out,
                    "{mantissa}e{:+03}",
                    exponent.parse::<i32>().unwrap_or_default()
                );
            } else {
                out.push_str(&value)
            }
        }
        _ => out.push_str(&v.to_string()),
    }
}

fn aware(s: &str) -> bool {
    if !s.is_ascii() {
        return false;
    }
    let Some((date, time)) = s.split_once(['T', ' ']) else {
        return false;
    };
    let Ok([y, m, d]): std::result::Result<[u32; 3], _> = date
        .split('-')
        .map(str::parse::<u32>)
        .collect::<std::result::Result<Vec<_>, _>>()
        .unwrap_or_default()
        .try_into()
    else {
        return false;
    };
    let last = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        _ => return false,
    };
    if date.len() != 10 || y == 0 || d == 0 || d > last {
        return false;
    }
    fn clock(s: &str) -> bool {
        let mut fields = s.split(':');
        let valid = |f: Option<&str>, max: u8| {
            f.is_some_and(|x| {
                x.len() == 2
                    && x.bytes().all(|b| b.is_ascii_digit())
                    && x.parse::<u8>().is_ok_and(|n| n < max)
            })
        };
        valid(fields.next(), 24)
            && valid(fields.next(), 60)
            && fields.next().is_none_or(|v| valid(Some(v), 60))
            && fields.next().is_none()
    }
    let t = if let Some(v) = time.strip_suffix('Z') {
        v
    } else if let Some((t, zone)) = time.split_once(['+', '-']) {
        if !clock(zone) {
            return false;
        }
        t
    } else {
        return false;
    };
    let t = if let Some((t, f)) = t.split_once(['.', ',']) {
        if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        t
    } else {
        t
    };
    clock(t)
}
fn correction(meta: &Value) -> Option<Value> {
    if meta.is_null() {
        return Some(Value::Null);
    }
    let Some(requests) = meta.as_object()?.get("fix_requests") else {
        return Some(Value::Null);
    };
    let Some(last) = requests.as_array()?.last() else {
        return Some(Value::Null);
    };
    if !matches!(last["kind"].as_str(), Some("amount" | "card"))
        || !(last["note"].is_null() || last["note"].is_string())
        || !aware(last["at"].as_str()?)
    {
        return None;
    }
    Some(json!({"kind":last["kind"],"note":last["note"],"requested_at":last["at"]}))
}

fn view(mut p: Value) -> Value {
    crate::timestamps::row(&mut p);
    let mut raw = Zeroizing::new(String::new());
    dump(
        &json!([
            p["id"],
            p["status"],
            p["provider"],
            p["amount"],
            p["currency"],
            p["expires_at"],
            p["receipt_file_id"],
            p["receipt_text"],
            p["meta"],
            p["fulfilled_at"]
        ]),
        &mut raw,
    );
    let revision = format!("{:x}", Sha256::digest(raw.as_bytes()));
    let correction = correction(&p["meta"]);
    let submitted = ["receipt_file_id", "receipt_text"]
        .iter()
        .any(|k| p[*k].as_str().is_some_and(|s| !s.is_empty()));
    let phase = match p["status"].as_str().unwrap_or("") {
        _ if p["provider"] != "card" => "not_card",
        "paid" => "paid",
        "failed" | "expired" | "refunded" | "disputed" | "voided" => "closed",
        "verifying" => "under_review",
        "pending" if correction.is_some() && !submitted => {
            if p["expired"] == true {
                "deadline_passed"
            } else if correction.as_ref().is_some_and(Value::is_object) {
                "correction_required"
            } else {
                "awaiting_receipt"
            }
        }
        _ => "unknown",
    };
    json!({"id":p["id"],"provider":p["provider"],"status":p["status"],"amount":p["amount"],"currency":p["currency"],"order_id":p["order_id"],"fulfilled":!p["fulfilled_at"].is_null(),"expires_at":p["expires_at"],"revision":revision,"correction":correction,"receipt_submitted":submitted,"phase":phase,"can_upload":matches!(phase,"awaiting_receipt"|"correction_required")})
}

pub(super) async fn execute(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    payment: Option<i64>,
    q: &HashMap<String, String>,
) -> Result<Value> {
    let before = if payment.is_none() {
        q.get("before")
            .map(|v| v.parse::<i64>().ok().filter(|n| *n > 0).ok_or(BAD))
            .transpose()?
    } else {
        None
    };
    let mut rows:Vec<Value>=sqlx::query_scalar("SELECT row_to_json(p) FROM (SELECT id,status,provider,amount,currency,order_id,expires_at,receipt_file_id,receipt_text,meta,fulfilled_at,expires_at<=now() AS expired
 FROM payments WHERE shop_id=$1 AND customer_id=$2 AND (id=$3 OR ($3::bigint IS NULL AND provider='card')) AND ($4::bigint IS NULL OR id<$4) ORDER BY id DESC LIMIT 21) p")
 .bind(shop).bind(id).bind(payment).bind(before).fetch_all(&mut **tx).await?;
    if payment.is_some() {
        return rows.pop().map(view).ok_or(Fail(404, "payment_not_found"));
    }
    let next = (rows.len() > 20).then(|| rows[19]["id"].clone());
    Ok(json!({"items":rows.into_iter().take(20).map(view).collect::<Vec<_>>(),"next_before":next}))
}

pub(super) const MAX: usize = 8 * 1024 * 1024;
static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
const STORAGE: Fail = Fail(502, "receipt_storage_failed");
const WAITING: Fail = Fail(409, "payment_not_waiting");

async fn form(headers: &HeaderMap, body: Bytes, legacy: bool) -> Result<(Option<String>, Bytes)> {
    let boundary = multer::parse_boundary(
        headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .ok_or(BAD)?,
    )
    .map_err(|_| BAD)?;
    let mut parts =
        multer::Multipart::new(axum::body::Body::from(body).into_data_stream(), boundary);
    let (mut rev, mut file) = (None, None);
    while let Some(field) = parts.next_field().await.map_err(|_| BAD)? {
        match field.name() {
            Some("file") if field.file_name().is_some() && file.is_none() => {
                file = Some(field.bytes().await.map_err(|_| BAD)?)
            }
            Some("expected_revision") if rev.is_none() => {
                let s = field.text().await.map_err(|_| BAD)?;
                if s.len() != 64
                    || !s
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                {
                    return Err(BAD);
                }
                rev = Some(s);
            }
            Some("file" | "expected_revision") => return Err(BAD),
            _ => {}
        }
    }
    if !legacy && rev.is_none() {
        return Err(BAD);
    }
    Ok((rev, file.ok_or(BAD)?))
}
fn fingerprint(raw: &[u8]) -> Option<String> {
    use image::{DynamicImage, ImageDecoder, ImageFormat, imageops};
    let reader = std::io::Cursor::new(raw);
    let decoder: Box<dyn ImageDecoder + '_> = match image::guess_format(raw).ok()? {
        ImageFormat::Jpeg => Box::new(image::codecs::jpeg::JpegDecoder::new(reader).ok()?),
        ImageFormat::Png => {
            let d = image::codecs::png::PngDecoder::new(reader).ok()?;
            if d.is_apng().ok()? {
                return None;
            }
            Box::new(d)
        }
        ImageFormat::WebP => {
            let d = image::codecs::webp::WebPDecoder::new(reader).ok()?;
            if d.has_animation() {
                return None;
            }
            Box::new(d)
        }
        _ => return None,
    };
    let (w, h) = decoder.dimensions();
    if w.min(h) == 0 || u64::from(w) * u64::from(h) > 20_000_000 {
        return None;
    }
    let gray = DynamicImage::from_decoder(decoder).ok()?.into_luma8();
    let small = imageops::resize(&gray, 9, 8, imageops::FilterType::Lanczos3);
    let bits = small
        .as_raw()
        .as_chunks::<9>()
        .0
        .iter()
        .flat_map(|r| r.windows(2))
        .fold(0u64, |acc, p| acc << 1 | u64::from(p[0] > p[1]));
    Some(format!("{bits:016x}"))
}
async fn store(who: &Identity, data: &[u8]) -> Result<String> {
    let mut random = [0u8; 16];
    getrandom::getrandom(&mut random).map_err(|_| DOWN)?;
    let boundary = format!("pauru{:032x}", u128::from_le_bytes(random));
    let mut body=format!("--{boundary}\r\nContent-Disposition: form-data; name=\"chat_id\"\r\n\r\n{}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"disable_notification\"\r\n\r\ntrue\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"photo\"; filename=\"receipt.jpg\"\r\nContent-Type: application/octet-stream\r\n\r\n",who.user.id).into_bytes();
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(12))
        .build()
        .map_err(|_| STORAGE)?;
    let result: Value = client
        .post(format!(
            "https://api.telegram.org/bot{}/sendPhoto",
            who.token.as_str()
        ))
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(body)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|_| STORAGE)?
        .json()
        .await
        .map_err(|_| STORAGE)?;
    result["result"]["photo"]
        .as_array()
        .and_then(|v| v.last())
        .and_then(|v| v["file_id"].as_str())
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .ok_or(STORAGE)
}
async fn locked(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    user: i64,
    id: i64,
) -> Result<Value> {
    let p:Value=sqlx::query_scalar("SELECT to_jsonb(p)||jsonb_build_object('expired',expires_at<=clock_timestamp()) FROM payments p WHERE shop_id=$1 AND customer_id=$2 AND id=$3 FOR UPDATE")
        .bind(shop).bind(user).bind(id).fetch_optional(&mut **tx).await?.ok_or(Fail(404,"payment_not_found"))?;
    Ok(view(p))
}
pub(super) async fn submit(
    tx: &mut Transaction<'_, Postgres>,
    who: &Identity,
    user: i64,
    id: i64,
    headers: &HeaderMap,
    body: Bytes,
    legacy: bool,
) -> Result<Value> {
    let (rev, file) = form(headers, body, legacy).await?;
    let shop = who.shop;
    let before = locked(tx, shop, user, id).await?;
    if let Some(rev) = rev {
        if before["revision"] != rev {
            return Err(Fail(409, "receipt_state_changed"));
        }
    } else if !before["correction"].is_null() {
        return Err(Fail(409, "receipt_revision_required"));
    }
    if before["can_upload"] != true {
        return Err(WAITING);
    }
    if file.len() > MAX {
        return Err(Fail(413, "receipt_too_large"));
    }
    let data = file.clone();
    let permit = SLOTS.acquire().await.map_err(|_| DOWN)?;
    let hash = tokio::task::spawn_blocking(move || {
        let _guard = permit;
        fingerprint(&data)
    })
    .await
    .map_err(|_| DOWN)?
    .ok_or(Fail(400, "receipt_invalid_image"))?;
    let stored = store(who, &file).await?;
    let after = attach(
        tx,
        shop,
        user,
        id,
        &before,
        Stored {
            stored,
            hash,
            digest: format!("{:x}", Sha256::digest(&file)),
        },
    )
    .await?;
    Ok(if legacy {
        json!({"status":after["status"]})
    } else {
        after
    })
}
struct Stored {
    stored: String,
    hash: String,
    digest: String,
}
async fn attach(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    user: i64,
    id: i64,
    before: &Value,
    receipt: Stored,
) -> Result<Value> {
    let Stored {
        stored,
        hash,
        digest,
    } = receipt;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
        .bind(format!("receipt-admission:{shop}"))
        .execute(&mut **tx)
        .await?;
    if locked(tx, shop, user, id).await?["can_upload"] != true {
        return Err(WAITING);
    }
    let duplicate:Option<i64>=sqlx::query_scalar("SELECT id::bigint FROM payments WHERE shop_id=$1 AND id<>$2 AND receipt_sha256=$3 ORDER BY id LIMIT 1").bind(shop).bind(id).bind(&digest).fetch_optional(&mut **tx).await?;
    let exact = duplicate.is_some();
    let duplicate = if exact {
        duplicate
    } else {
        let bits = u64::from_str_radix(&hash, 16).map_err(|_| DOWN)?;
        let rows:Vec<(i64,String)>=sqlx::query_as("SELECT id::bigint,receipt_phash FROM payments WHERE shop_id=$1 AND id<>$2 AND receipt_phash IS NOT NULL ORDER BY id DESC LIMIT 5000").bind(shop).bind(id).fetch_all(&mut **tx).await?;
        rows.into_iter()
            .find(|(_, h)| u64::from_str_radix(h, 16).is_ok_and(|b| (bits ^ b).count_ones() <= 6))
            .map(|r| r.0)
    };
    sqlx::query("UPDATE payments SET status='verifying',receipt_file_id=$2,receipt_text=NULL,receipt_sha256=$3,receipt_phash=$4,duplicate_of_id=$5,
        meta=(coalesce(meta::jsonb,'{}')||jsonb_build_object('receipt_at',clock_timestamp()))::json,updated_at=now() WHERE id=$1")
        .bind(id).bind(stored).bind(digest).bind(hash).bind(duplicate).execute(&mut **tx).await?;
    let cfg:Value=sqlx::query_scalar("SELECT coalesce(jsonb_object_agg(key,value),'{}') FROM shop_settings WHERE shop_id=$1 AND key IN ('receipt_duplicate_block','card_auto_approve','card_auto_max_amount','card_auto_min_history')").bind(shop).fetch_one(&mut **tx).await?;
    if exact && cfg["receipt_duplicate_block"] == true {
        sqlx::query("UPDATE payments SET status='failed',reviewed_at=now(),reviewed_by_staff_id=NULL,review_note='duplicate receipt',failure_reason='rejected' WHERE id=$1").bind(id).execute(&mut **tx).await?;
    } else if duplicate.is_none() && cfg["card_auto_approve"] == true {
        auto_approve(tx, shop, id, &cfg).await?;
    }
    let after = locked(tx, shop, user, id).await?;
    if after["status"] == "verifying" {
        let key = format!(
            "{}:{}",
            before["revision"].as_str().ok_or(DOWN)?,
            after["revision"].as_str().ok_or(DOWN)?
        );
        enqueue(
            tx,
            shop,
            id,
            "notify",
            "receipt_review",
            json!({"payment_id":id,"duplicate_of":duplicate}),
            format!("review:{:x}", Sha256::digest(key)),
        )
        .await?;
    }
    Ok(after)
}
async fn auto_approve(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    cfg: &Value,
) -> Result<()> {
    let result=sqlx::query("UPDATE payments p SET status='paid',paid_at=now(),review_note='auto-approved',provider_tx_id='card:'||p.id::text,reviewed_at=NULL,reviewed_by_staff_id=NULL
        FROM customers c WHERE p.shop_id=$1 AND p.id=$2 AND p.status='verifying' AND p.provider='card' AND p.duplicate_of_id IS NULL
        AND p.amount BETWEEN 1 AND $3 AND coalesce(p.meta->>'fix_requests','[]')='[]'
        AND c.shop_id=p.shop_id AND c.id=p.customer_id AND c.card_trust<>'blocked' AND c.risk NOT IN ('medium','high')
        AND (c.card_trust='trusted' OR ((SELECT count(*) FROM payments WHERE shop_id=$1 AND customer_id=c.id AND provider='card' AND status='paid' AND reviewed_by_staff_id IS NOT NULL)>=$4
        AND NOT EXISTS(SELECT FROM payments WHERE shop_id=$1 AND customer_id=c.id AND provider='card' AND (status='voided' OR (status IN ('failed','disputed') AND reviewed_at IS NOT NULL)))))")
        .bind(shop).bind(id).bind(cfg["card_auto_max_amount"].as_i64().unwrap_or(300000)).bind(cfg["card_auto_min_history"].as_i64().unwrap_or(3)).execute(&mut **tx).await?;
    if result.rows_affected() == 1 {
        enqueue(
            tx,
            shop,
            id,
            "payments",
            "fulfill",
            json!({"payment_id":id}),
            "fulfill".into(),
        )
        .await?;
    }
    Ok(())
}
async fn enqueue(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    name: &str,
    kind: &str,
    payload: Value,
    suffix: String,
) -> Result<()> {
    use pauru_server::queue;
    queue::enqueue(
        tx,
        queue::Job {
            shop: Some(shop),
            queue: name,
            kind,
            payload: &payload,
            dedupe: Some(&format!("payment:{id}:{suffix}")),
            maximum: 8,
            delay_seconds: 0.,
        },
        None,
    )
    .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "local PostgreSQL"]
async fn receipt_admission_and_duplicate_policy() {
    let url = std::env::var("PAURU_TEST_DATABASE_URL")
        .unwrap()
        .replace("postgresql+asyncpg://", "postgresql://");
    assert!(url.contains("@127.0.0.1:") && url.ends_with("_test"));
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let mut tx = pool.begin().await.unwrap();
    sqlx::raw_sql("SET LOCAL search_path=pg_temp;
        CREATE TEMP TABLE customers(id bigint,shop_id bigint,card_trust text,risk text);
        INSERT INTO customers VALUES(1,1,'trusted','low');
        CREATE TEMP TABLE payments(id bigint,shop_id bigint,customer_id bigint,provider text,status text,amount bigint,meta json,receipt_file_id text,receipt_text text,receipt_sha256 text,receipt_phash text,duplicate_of_id bigint,expires_at timestamptz,fulfilled_at timestamptz,updated_at timestamptz,paid_at timestamptz,reviewed_at timestamptz,reviewed_by_staff_id bigint,review_note text,failure_reason text,provider_tx_id text);
        INSERT INTO payments(id,shop_id,customer_id,provider,status,amount,meta) SELECT i,1,1,'card','pending',50,'{}' FROM generate_series(1,4) i;
        CREATE TEMP TABLE shop_settings(shop_id bigint,key text,value json);
        INSERT INTO shop_settings VALUES(1,'receipt_duplicate_block','true'),(1,'card_auto_approve','true');
        CREATE TEMP TABLE jobs(id bigserial,shop_id bigint,queue text,kind text,payload json,status text,attempts int,max_attempts int,dedupe_key text unique,run_at timestamptz,created_at timestamptz,updated_at timestamptz);").execute(&mut *tx).await.unwrap();
    for (id, digest, hash, expected) in [
        (1, "one", "0000000000000000", "paid"),
        (2, "one", "0000000000000000", "failed"),
        (3, "two", "0000000000000001", "verifying"),
        (4, "three", "ffffffffffffffff", "verifying"),
    ] {
        if id == 4 {
            sqlx::query("UPDATE customers SET risk='high'")
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        let before = locked(&mut tx, 1, 1, id).await.unwrap();
        let after = attach(
            &mut tx,
            1,
            1,
            id,
            &before,
            Stored {
                stored: "file".into(),
                hash: hash.into(),
                digest: digest.into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(after["status"], expected);
        assert_ne!(before["revision"], after["revision"]);
        assert_eq!(after["can_upload"], false);
    }
    let kinds: Vec<String> = sqlx::query_scalar("SELECT kind FROM jobs ORDER BY id")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    assert_eq!(kinds, ["fulfill", "receipt_review", "receipt_review"]);
    tx.rollback().await.unwrap();
}
