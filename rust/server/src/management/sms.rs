use super::*;
use axum::{Json, http::StatusCode, response::IntoResponse};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, sync::LazyLock};
use subtle::ConstantTimeEq;

static WORDS: LazyLock<HashMap<String, Vec<String>>> = LazyLock::new(|| {
    let raw: Value =
        serde_json::from_str(include_str!("../../../../paurubot/payments/bank_sms.json")).unwrap();
    raw.as_object()
        .unwrap()
        .iter()
        .filter_map(|(k, v)| {
            Some((
                k.clone(),
                v.as_array()?
                    .iter()
                    .map(|x| x.as_str().unwrap().to_string())
                    .collect(),
            ))
        })
        .collect()
});
fn normalize(text: &str) -> String {
    static FOOTER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)\n\s*SIM\d*[_ :].*$").unwrap());
    let text: String = text
        .chars()
        .take(2000)
        .map(|c| match c {
            '۰'..='۹' => char::from_u32(c as u32 - '۰' as u32 + 48).unwrap(),
            '٠'..='٩' => char::from_u32(c as u32 - '٠' as u32 + 48).unwrap(),
            'ي' => 'ی',
            'ك' => 'ک',
            'ة' => 'ه',
            '\u{200c}' => ' ',
            '٬' | '،' => ',',
            _ => c,
        })
        .collect();
    FOOTER
        .replace(&text.replace("\r\n", "\n").replace('\r', "\n"), "")
        .lines()
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}
fn parse(raw: &str) -> Option<(i64, &'static str)> {
    static DATE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\d{2,4}\s*[/.-]\s*\d{1,2}\s*[/.-]\s*\d{1,4}").unwrap());
    static TIME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\d{1,2}\s*:\s*\d{2}(?:\s*:\s*\d{2})?").unwrap());
    static AMOUNT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"([+-]?)\s*([0-9]{1,3}(?:,[0-9]{3})+|[0-9]{4,})(\s*[+-])?").unwrap()
    });
    let mut signed = BTreeSet::new();
    let mut worded = BTreeSet::new();
    let mut withdrew = false;
    let mut deposited = false;
    for line in raw.lines() {
        let line = DATE.replace_all(line, " ");
        let line = TIME.replace_all(&line, " ");
        let has = |k: &str| WORDS[k].iter().any(|w| line.contains(w));
        if has("balance") {
            continue;
        }
        let withdrawal = has("withdrawal");
        let deposit = has("deposit") && !withdrawal;
        deposited |= deposit;
        withdrew |= withdrawal;
        let eligible = deposit || has("amount") && !withdrawal;
        let boundary = |c: char| c.is_numeric() || matches!(c, ',' | '*');
        for cap in AMOUNT.captures_iter(&line) {
            let digits = cap.get(2)?;
            if line[..digits.start()]
                .chars()
                .next_back()
                .is_some_and(boundary)
                || line[digits.end()..].chars().next().is_some_and(boundary)
            {
                continue;
            }
            let digits = digits.as_str();
            if !digits.contains(',') && digits.len() > 10 {
                continue;
            }
            let amount = digits
                .replace(',', "")
                .parse::<i64>()
                .ok()?
                .checked_mul(if has("toman") { 10 } else { 1 })?;
            if amount <= 0 {
                continue;
            }
            let after = cap.get(3).map_or("", |m| m.as_str().trim());
            if &cap[1] == "-" || after == "-" {
                withdrew = true
            } else if &cap[1] == "+" || after == "+" {
                signed.insert(amount);
            } else if eligible && (digits.contains(',') || !has("account")) {
                worded.insert(amount);
            }
        }
    }
    if signed.len() == 1 {
        return Some((*signed.first()?, "sign"));
    }
    if signed.is_empty() && !withdrew && deposited && worded.len() == 1 {
        return Some((*worded.first()?, "word"));
    }
    None
}

fn fields(headers: &HeaderMap, bytes: &[u8]) -> Value {
    let text = String::from_utf8_lossy(bytes);
    if headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| s.to_ascii_lowercase().contains("json"))
        || text.trim_start().starts_with('{')
    {
        serde_json::from_str(&text).unwrap_or_default()
    } else {
        let mut map = serde_json::Map::new();
        for (k, v) in form_urlencoded::parse(bytes) {
            map.entry(k.into_owned()).or_insert(json!(v));
        }
        Value::Object(map)
    }
}
fn first(v: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| {
        match &v[*k] {
            Value::String(s) => Some(s.trim().to_owned()),
            x if x.is_number() || x.is_boolean() => Some(x.to_string()),
            _ => None,
        }
        .filter(|s| !s.is_empty())
    })
}
fn flag(v: &Value, key: &str) -> bool {
    first(v, &[key])
        .is_some_and(|x| matches!(x.to_ascii_lowercase().as_str(), "1" | "yes" | "true"))
}
fn forwarder(v: &Value) -> Option<(i64, &'static str)> {
    if !flag(v, "is_deposit") {
        return None;
    }
    let amount = first(v, &["amount"])?.replace(',', "");
    if !amount.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let unit = first(v, &["unit"])
        .unwrap_or_else(|| "rial".into())
        .to_ascii_lowercase();
    let n = amount
        .parse::<i64>()
        .ok()?
        .checked_mul(match unit.as_str() {
            "rial" => 1,
            "toman" => 10,
            _ => return None,
        })?;
    (n > 0).then_some((n, "forwarder"))
}

async fn authorized(app: &App, shop: i64, headers: &HeaderMap, v: &Value) -> Result<bool> {
    let secret:Option<Value>=sqlx::query_scalar("SELECT s.value FROM shop_settings s JOIN shop_settings e ON e.shop_id=s.shop_id AND e.key='card_sms_enabled' AND e.value::jsonb='true' WHERE s.shop_id=$1 AND s.key='card_sms_secret'").bind(shop).fetch_optional(&app.db).await?;
    let Some(secret) = secret else {
        return Ok(false);
    };
    let expected = zeroize::Zeroizing::new(if let Some(enc) = secret["enc"].as_str() {
        stock::secret_cipher(b"payment")?
            .decrypt(enc)
            .map_err(|_| Failure::Unavailable)?
    } else {
        secret.as_str().unwrap_or_default().as_bytes().to_vec()
    });
    let header = |k: &str| headers.get(k).and_then(|h| h.to_str().ok());
    let key = header("x-api-key")
        .filter(|s| !s.is_empty())
        .map(|s| s.trim().to_owned())
        .or_else(|| {
            let (scheme, value) = header("authorization")?.trim().split_once(' ')?;
            scheme
                .eq_ignore_ascii_case("bearer")
                .then(|| value.trim().to_owned())
        })
        .or_else(|| first(v, &["key", "api_key", "secret"]))
        .unwrap_or_default();
    Ok(
        std::str::from_utf8(&expected).is_ok_and(|s| s.chars().count() >= 24)
            && bool::from(expected.as_slice().ct_eq(key.as_bytes())),
    )
}

async fn paid(c: &mut Context<'_>, id: i64, reference: &str, reviewer: Option<i64>) -> Result<()> {
    sqlx::query("UPDATE payments SET status='paid',provider_tx_id=$3,paid_at=now(),reviewed_by_staff_id=$4,reviewed_at=CASE WHEN $4::bigint IS NULL THEN NULL ELSE now() END,updated_at=now() WHERE id=$1 AND shop_id=$2 AND provider='card' AND status IN ('created','pending','verifying') RETURNING id").bind(id).bind(c.shop).bind(reference).bind(reviewer).fetch_one(&mut *c.db).await?;
    actions::queue_job(
        c,
        "payments",
        "fulfill",
        json!({"payment_id":id}),
        Some(&format!("payment:{id}:fulfill")),
    )
    .await
}

pub(super) async fn attach(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let deposit = r.id.ok_or(Failure::NotFound)?;
    let id = r.body["payment_id"]
        .as_i64()
        .ok_or(Failure::Invalid(vec!["payment_id"]))?;
    let (rial, state): (i64, String) = sqlx::query_as(
        "SELECT amount_rial,status FROM card_sms_deposits WHERE shop_id=$1 AND id=$2 FOR UPDATE",
    )
    .bind(c.shop)
    .bind(deposit)
    .fetch_optional(&mut *c.db)
    .await?
    .ok_or(Failure::NotFound)?;
    if state != "pending" {
        return Err(Failure::Conflict("deposit_not_pending"));
    }
    let (amount,open):(i64,bool)=sqlx::query_as("SELECT amount,provider='card' AND status IN ('created','pending','verifying') FROM payments WHERE shop_id=$1 AND id=$2 FOR UPDATE").bind(c.shop).bind(id).fetch_optional(&mut *c.db).await?.ok_or(Failure::HttpError(404,"payment_not_found"))?;
    if !open {
        return Err(Failure::Conflict("payment_not_open"));
    }
    let ok = rial > 0 && amount.checked_mul(10) == Some(rial);
    let reference = format!("sms:{deposit}");
    if ok {
        paid(c, id, &reference, Some(c.staff)).await?
    } else {
        sqlx::query("UPDATE payments SET status='disputed',failure_reason='amount mismatch',updated_at=now(),meta=coalesce(meta::jsonb,'{}')||jsonb_build_object('disputed_tx',$3::text,'disputed_amount',$4::bigint) WHERE id=$1 AND shop_id=$2").bind(id).bind(c.shop).bind(reference).bind(rial.max(0)/10).execute(&mut *c.db).await?;
    }
    let status = if ok { "attached" } else { "disputed" };
    sqlx::query("UPDATE card_sms_deposits SET payment_id=$3,status=$4,updated_at=now() WHERE id=$1 AND shop_id=$2").bind(deposit).bind(c.shop).bind(id).bind(status).execute(&mut *c.db).await?;
    c.audit(
        "card_sms_deposit.attach",
        "card_sms_deposit",
        Some(deposit),
        None,
        Some(json!({"payment_id":id,"credited":ok})),
    )
    .await?;
    Ok(json!({"ok":ok,"status":status}))
}

async fn process(app: &App, shop: i64, headers: HeaderMap, bytes: Bytes) -> Result<&'static str> {
    let v = fields(&headers, &bytes);
    let text = first(&v, &["text", "message", "msg", "content", "body"]);
    let allowed = text.is_some() && authorized(app, shop, &headers, &v).await?;
    let mut redis = app
        .cache
        .get_multiplexed_async_connection()
        .await
        .map_err(|_| Failure::Unavailable)?;
    let key = if allowed {
        format!("rl:card-sms:{shop}")
    } else {
        "rl:card-sms-refused:127.0.0.1".into()
    };
    let hits = pauru_server::webapp::hit(&mut redis, &key, 60)
        .await
        .map_err(|_| Failure::Unavailable)?;
    if !allowed {
        return Err(Failure::HttpError(
            if hits > 30 { 429 } else { 401 },
            "unauthorized",
        ));
    }
    if hits > 120 {
        return Err(Failure::HttpError(429, "rate_limited"));
    }
    if flag(&v, "test") {
        return Ok("test");
    }
    let text = normalize(&text.unwrap_or_default());
    let Some((rial, source)) = parse(&text).or_else(|| forwarder(&v)) else {
        return Ok("not_deposit");
    };
    let digest = format!("{:x}", Sha256::digest(format!("{shop}\n{text}")));
    let fingerprint = format!("sms:{}", &digest[..48]);
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION READ WRITE")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
        .bind(format!("card-amount:{shop}"))
        .execute(&mut *tx)
        .await?;
    // A previously unmatched deposit must never automatically pay a newer invoice.
    if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM payments WHERE provider='card' AND provider_tx_id=$1) OR EXISTS(SELECT FROM card_sms_deposits WHERE shop_id=$2 AND fingerprint=$1)").bind(&fingerprint).bind(shop).fetch_one(&mut *tx).await?{return Ok("duplicate")}
    let rows: Vec<(i64, String)> = if rial % 10 == 0 {
        sqlx::query_as("SELECT id,status FROM payments WHERE shop_id=$1 AND provider='card' AND status IN ('pending','verifying') AND amount=$2 ORDER BY id LIMIT 2 FOR UPDATE").bind(shop).bind(rial/10).fetch_all(&mut *tx).await?
    } else {
        vec![]
    };
    let mut ctx = Context {
        db: &mut tx,
        shop,
        staff: 0,
        cid: sessions::request_id(&headers),
    };
    let snippet: String = text.chars().take(500).collect();
    let (outcome, payment, body) = if let [(id, status)] = rows.as_slice() {
        let message = first(&v, &["id", "message_id"])
            .map(|s| {
                s.chars()
                    .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | ':' | '-'))
                    .take(128)
                    .collect::<String>()
            })
            .filter(|s| !s.is_empty());
        sqlx::query("UPDATE payments SET review_note='auto-approved: bank sms',meta=coalesce(meta::jsonb,'{}')||jsonb_build_object('bank_sms',jsonb_build_object('at',now(),'source',$3::text,'message_id',$4::text)) WHERE id=$1 AND shop_id=$2").bind(id).bind(shop).bind(source).bind(message).execute(&mut *ctx.db).await?;
        paid(&mut ctx, *id, &fingerprint, None).await?;
        if status == "verifying" {
            actions::queue_job(
                &mut ctx,
                "notify",
                "review_decided",
                json!({"payment_id":id,"outcome":"approved","by":"bank SMS"}),
                None,
            )
            .await?;
        }
        ("approved", Some(*id), None)
    } else {
        sqlx::query("INSERT INTO card_sms_deposits(shop_id,fingerprint,amount_rial,text,status,note,created_at,updated_at) VALUES($1,$2,$3,$4,'pending','',now(),now())").bind(shop).bind(&fingerprint).bind(rial).bind(&snippet).execute(&mut *ctx.db).await?;
        (
            if rows.is_empty() {
                "unmatched"
            } else {
                "ambiguous"
            },
            None,
            Some(snippet),
        )
    };
    actions::queue_job(&mut ctx,"notify","card_sms",json!({"outcome":outcome,"payment_id":payment,"amount_rial":rial,"candidates":rows.len(),"text":body}),Some(&format!("{fingerprint}:report"))).await?;
    tx.commit().await?;
    Ok(outcome)
}

pub(super) async fn receive(
    State(app): State<App>,
    Path(shop): Path<i64>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (status, result) = match process(&app, shop, headers, body).await {
        Ok(outcome) => (StatusCode::OK, json!({"status":outcome})),
        Err(Failure::HttpError(code, detail)) => (
            StatusCode::from_u16(code).unwrap_or(StatusCode::UNAUTHORIZED),
            json!({"error":detail}),
        ),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error":"unavailable"}),
        ),
    };
    (status, [("cache-control", "no-store")], Json(result)).into_response()
}

#[test]
fn amounts() {
    for (s, n) in [
        (
            "بانک ملی\nانتقال:1,250,000+\nحساب:0101234567\nمانده:5,000,000\n1403/08/12-14:22",
            1250000,
        ),
        (
            "بانك ملت\nحساب 1234567890\nواريز 2,500,000\nمانده 9,000,000\n14:30",
            2500000,
        ),
        (
            "واریز به حساب شما\nمبلغ: 3,000,000 ریال\nمانده: 10,000,000 ریال",
            3000000,
        ),
        ("مبلغ 150,000 تومان به حساب شما واریز شد", 1500000),
        ("انتقال:۱٬۲۵۰٬۰۰۰+\nمانده:۸٬۰۰۰٬۰۰۰", 1250000),
        (
            "+2,000,000\nکارت 6037****1234\n1403/08/12\nSIM1_Irancell\ndevice: A52",
            2000000,
        ),
    ] {
        assert_eq!(parse(&normalize(s)).unwrap().0, n)
    }
    for s in [
        "برداشت:1,000,000-\nمانده:4,000,000",
        "خرید 200,000 ریال از فروشگاه\nمانده 3,000,000",
        "انتقال:1,000,000+\nانتقال:2,000,000+",
        "رمز پویا: 123456",
        "کد تایید شما 4821 است\nارسال از +989121234567",
        "مانده حساب شما 7,000,000 ریال",
        "",
    ] {
        assert!(parse(&normalize(s)).is_none())
    }
}
