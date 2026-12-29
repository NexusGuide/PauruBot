//! Preserve Python's file envelope and duplicate identities for both legacy and multipart stock.
use super::*;
use base64::engine::general_purpose::STANDARD;

#[derive(serde::Deserialize)]
struct Form {
    plan_id: i64,
    name: String,
    mode: Option<String>,
    parts: Vec<Part>,
}
const INVALID: Failure = Failure::Rule("validation_error");
fn valid_filename(s: &str) -> bool {
    let Some((stem, ext)) = s.rsplit_once('.') else {
        return false;
    };
    (1..=90).contains(&stem.chars().count())
        && stem
            .chars()
            .all(|c| c.is_alphanumeric() || "_ .()-".contains(c))
        && matches!(
            ext.to_ascii_lowercase().as_str(),
            "txt" | "conf" | "ovpn" | "json" | "yaml" | "yml" | "npv" | "pcf" | "ehi"
        )
}
fn valid_url(s: &str) -> bool {
    if s.chars().count() > 2048 || s.bytes().any(|b| b <= 32 || b == 127 || b == b'\\') {
        return false;
    }
    let Ok(u) = reqwest::Url::parse(s) else {
        return false;
    };
    matches!(u.scheme(), "http" | "https")
        && u.host_str().is_some()
        && u.username().is_empty()
        && u.password().is_none()
}
impl Part {
    fn identity(&self, used: &mut usize) -> Result<String> {
        if self
            .filename
            .as_deref()
            .is_some_and(|s| !s.is_empty() && !valid_filename(s))
            || self
                .subscription_url
                .as_deref()
                .is_some_and(|s| !s.is_empty() && !valid_url(s))
        {
            return Err(INVALID);
        }
        let raw = if let Some(b64) = &self.data {
            if !self.text.is_empty()
                || self.filename.as_deref().is_none_or(str::is_empty)
                || b64.len() > 1_398_104
            {
                return Err(INVALID);
            }
            STANDARD.decode(b64).map_err(|_| INVALID)?
        } else {
            if self.text.trim().is_empty() {
                return Err(INVALID);
            }
            self.text.as_bytes().to_vec()
        };
        if raw.is_empty() || raw.len() > 1_048_576 {
            return Err(INVALID);
        }
        *used += raw.len();
        if *used > 8 * 1024 * 1024 {
            return Err(INVALID);
        }
        Ok(match std::str::from_utf8(&raw) {
            Ok(s) => s.trim().to_owned(),
            Err(_) => format!("binary:{}", STANDARD.encode(raw)),
        })
    }
    fn compact(&self) -> Value {
        let mut value = json!(self);
        if let Some(obj) = value.as_object_mut() {
            obj.retain(|k, v| {
                !(v.is_null() || (k == "text" && v == "") || (k == "as_file" && v == false))
            });
        }
        value
    }
}

fn make_entry(name: String, parts: &[Part], used: &mut usize) -> Result<Entry> {
    let mut ids = parts
        .iter()
        .map(|p| p.identity(used))
        .collect::<Result<Vec<_>>>()?;
    ids.sort();
    // Python's digest uses json.dumps with a space after the comma for bundles.
    let identity = if ids.len() == 1 {
        ids.remove(0)
    } else {
        format!(
            "[{}]",
            ids.iter()
                .map(|s| json!(s).to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let payload = format!(
        "{ENVELOPE}{}",
        Value::Array(parts.iter().map(Part::compact).collect())
    );
    Ok(Entry {
        identity,
        name: Some(name),
        count: parts.len(),
        payload,
    })
}
pub(super) async fn run(c: &mut Context<'_>, body: &Value) -> Result<Value> {
    let form: Form = serde_json::from_value(body.clone()).map_err(|_| INVALID)?;
    if body.get("mode").is_some_and(Value::is_null) {
        return Err(INVALID);
    }
    let mode = form.mode.as_deref().unwrap_or("single");
    let name = form.name.trim();
    if name.is_empty()
        || form.name.chars().count() > 80
        || form.name.chars().any(|c| c < ' ')
        || form.plan_id < 1
    {
        return Err(INVALID);
    }
    let n = form.parts.len();
    if !match mode {
        "single" => n == 1,
        "bulk" => (1..=200).contains(&n),
        "bundle" => (1..=20).contains(&n),
        _ => false,
    } {
        return Err(INVALID);
    }
    let available: bool =
        sqlx::query_scalar("SELECT delivery='stock' FROM plans WHERE shop_id=$1 AND id=$2")
            .bind(c.shop)
            .bind(form.plan_id)
            .fetch_optional(&mut *c.db)
            .await?
            .ok_or(Failure::NotFound)?;
    if !available {
        return Err(Failure::Rule("plan_unavailable"));
    }
    let mut used = 0;
    let entries = if mode == "bulk" {
        form.parts
            .iter()
            .enumerate()
            .map(|(i, p)| {
                make_entry(
                    format!("{name}-{}", i + 1),
                    std::slice::from_ref(p),
                    &mut used,
                )
            })
            .collect::<Result<Vec<_>>>()?
    } else {
        vec![make_entry(name.to_owned(), &form.parts, &mut used)?]
    };
    let (added, duplicates) = insert(c, form.plan_id, entries, None).await?;
    c.audit(
        "stock.import",
        "plan",
        Some(form.plan_id),
        None,
        Some(json!({"added":added,"duplicates":duplicates,"mode":mode})),
    )
    .await?;
    Ok(json!({"added":added,"duplicates":duplicates}))
}
#[test]
fn validate_file_metadata() {
    assert!(valid_filename("سرویس 2.conf"));
    for name in ["../one.txt", "evil.html", "a\u{202e}.txt", "dir/file.ovpn"] {
        assert!(!valid_filename(name))
    }
    assert!(valid_url("https://example.test/x"));
    assert!(!valid_url("https://u:pass@example.test"));
    assert!(!valid_url("file:///etc/hosts"));
}
