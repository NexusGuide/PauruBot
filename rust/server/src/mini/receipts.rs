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
