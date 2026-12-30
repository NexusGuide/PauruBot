use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use pauru_server::{ledger, wallet};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
const INVALID: Fail = Fail(409, "transfer_quote_invalid");
const OFF: Fail = Fail(400, "transfer_off");
const NONE: Fail = Fail(400, "transfer_no_recipient");
const FUNDS: Fail = Fail(400, "insufficient_balance");
const UNAVAILABLE: Fail = Fail(400, "transfer_unavailable");
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Quote {
    recipient: String,
    amount: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Confirmation {
    token: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Consent {
    version: u8,
    shop: i64,
    sender: i64,
    recipient: i64,
    amount: i64,
    currency: String,
    expires: i64,
    nonce: String,
}
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(s, "{b:02x}").unwrap()
    }
    s
}
fn mac(master: &str, raw: &str) -> Result<Hmac<Sha256>> {
    if master.chars().count() < 32 {
        return Err(UNAVAILABLE);
    }
    let mut key = Hmac::<Sha256>::new_from_slice(master.as_bytes()).map_err(|_| UNAVAILABLE)?;
    key.update(b"paurubot:wallet-transfer:v1");
    let mut signature =
        Hmac::<Sha256>::new_from_slice(&key.finalize().into_bytes()).map_err(|_| UNAVAILABLE)?;
    signature.update(raw.as_bytes());
    Ok(signature)
}
impl Consent {
    fn bytes(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(|_| INVALID)
    }
    fn encode(&self, master: &str) -> Result<String> {
        let raw = URL_SAFE_NO_PAD.encode(self.bytes()?);
        Ok(format!(
            "{raw}.{}",
            hex(&mac(master, &raw)?.finalize().into_bytes())
        ))
    }
    fn decode(master: &str, token: &str, shop: i64, sender: i64, currency: &str) -> Result<Self> {
        if !(64..=2048).contains(&token.len()) {
            return Err(BAD);
        }
        let (raw, sig) = token.split_once('.').ok_or(INVALID)?;
        if sig.len() != 64 || !sig.is_ascii() {
            return Err(INVALID);
        }
        let mut bytes = [0; 32];
        for (n, b) in bytes.iter_mut().enumerate() {
            *b = u8::from_str_radix(&sig[n * 2..n * 2 + 2], 16).map_err(|_| INVALID)?
        }
        mac(master, raw)?
            .verify_slice(&bytes)
            .map_err(|_| INVALID)?;
        let c: Self = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(raw).map_err(|_| INVALID)?)
            .map_err(|_| INVALID)?;
        if c.version != 1
            || c.shop != shop
            || c.sender != sender
            || c.recipient <= 0
            || c.currency != currency
            || c.expires <= 0
            || !(1..=100_000_000).contains(&c.amount)
            || c.nonce.len() != 32
            || !c
                .nonce
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || c.encode(master)? != token
        {
            return Err(INVALID);
        }
        Ok(c)
    }
}
fn now() -> Result<i64> {
    Ok(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| DOWN)?
        .as_secs() as i64)
}
async fn check(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    amount: i64,
    cfg: &Value,
) -> Result<()> {
    if cfg["enabled"] != true {
        return Err(OFF);
    }
    if amount < cfg["minimum"].as_i64().ok_or(DOWN)? {
        return Err(Fail(400, "transfer_min"));
    }
    let cap = cfg["daily_maximum"].as_i64().ok_or(DOWN)?;
    if cap != 0 {
        let sent:i64=sqlx::query_scalar("SELECT coalesce(sum(-e.amount),0)::bigint FROM ledger_entries e JOIN ledger_accounts a ON a.id=e.account_id JOIN ledger_journals j ON j.id=e.journal_id WHERE a.shop_id=$1 AND a.customer_id=$2 AND a.kind='wallet' AND e.amount<0 AND j.kind='transfer' AND e.created_at>=clock_timestamp()-interval '24 hours'").bind(shop).bind(id).fetch_one(&mut **tx).await?;
        if sent.saturating_add(amount) > cap {
            return Err(Fail(400, "transfer_daily_max"));
        }
    }
    Ok(())
}
async fn balance(tx: &mut Transaction<'_, Postgres>, shop: i64, id: i64) -> Result<i64> {
    Ok(sqlx::query_scalar("SELECT balance::bigint FROM ledger_accounts WHERE shop_id=$1 AND customer_id=$2 AND code=$3").bind(shop).bind(id).bind(format!("wallet:{id}")).fetch_optional(&mut **tx).await?.unwrap_or(0))
}
pub(super) async fn quote(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    master: &str,
    body: Bytes,
) -> Result<Value> {
    let Quote { recipient, amount } = serde_json::from_slice(&body).map_err(|_| BAD)?;
    let raw = recipient.trim();
    let (tid, name) = if let Some(tag) = raw.strip_prefix('@') {
        if !(1..=32).contains(&tag.len())
            || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(BAD);
        }
        (None, Some(tag.to_ascii_lowercase()))
    } else {
        if raw.len() > 19 || !raw.bytes().all(|b| b.is_ascii_digit()) {
            return Err(BAD);
        }
        (
            Some(raw.parse::<i64>().ok().filter(|v| *v > 0).ok_or(BAD)?),
            None,
        )
    };
    if !(1..=100_000_000).contains(&amount) {
        return Err(BAD);
    }
    let cfg = history::policy(tx, shop).await?;
    check(tx, shop, id, amount, &cfg).await?;
    let (recipient,view):(i64,Value)=sqlx::query_as("SELECT id::bigint,json_build_object('telegram_id',telegram_id,'name',first_name,'username',username) FROM customers WHERE shop_id=$1 AND (telegram_id=$2 OR lower(username)=$3) AND NOT is_banned AND telegram_id>0 ORDER BY id LIMIT 1").bind(shop).bind(tid).bind(name).fetch_optional(&mut **tx).await?.ok_or(NONE)?;
    if recipient == id {
        return Err(Fail(400, "transfer_self"));
    }
    if balance(tx, shop, id).await? < amount {
        return Err(FUNDS);
    }
    let mut nonce = [0u8; 16];
    getrandom::getrandom(&mut nonce).map_err(|_| UNAVAILABLE)?;
    let c = Consent {
        version: 1,
        shop,
        sender: id,
        recipient,
        amount,
        currency: cfg["currency"].as_str().ok_or(DOWN)?.to_owned(),
        expires: now()? + 300,
        nonce: hex(&nonce),
    };
    Ok(
        json!({"token":c.encode(master)?,"amount":amount,"currency":c.currency,"expires_at":c.expires,"recipient":view}),
    )
}
async fn completed(
    tx: &mut Transaction<'_, Postgres>,
    c: &Consent,
    key: &str,
) -> Result<Option<Value>> {
    let prior:Option<i64>=sqlx::query_scalar("SELECT id::bigint FROM ledger_journals WHERE idempotency_key=$1 AND shop_id=$2 AND kind='transfer' AND reference_type='customer' AND reference_id=$3").bind(key).bind(c.shop).bind(c.recipient).fetch_optional(&mut **tx).await?;
    if let Some(journal) = prior {
        return Ok(Some(
            json!({"journal_id":journal,"amount":c.amount,"replayed":true,"balance":balance(tx,c.shop,c.sender).await?}),
        ));
    }
    Ok(None)
}
pub(super) async fn confirm(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    master: &str,
    body: Bytes,
) -> Result<Value> {
    let Confirmation { token } = serde_json::from_slice(&body).map_err(|_| BAD)?;
    let currency: String = sqlx::query_scalar("SELECT currency FROM shops WHERE id=$1")
        .bind(shop)
        .fetch_one(&mut **tx)
        .await?;
    let c = Consent::decode(master, &token, shop, id, &currency)?;
    let key = format!(
        "transfer:webapp:{shop}:{id}:{:x}",
        Sha256::digest(c.bytes()?)
    );
    if let Some(v) = completed(tx, &c, &key).await? {
        return Ok(v);
    }
    if c.recipient == id
        || !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM customers WHERE shop_id=$1 AND id=$2)",
        )
        .bind(shop)
        .bind(c.recipient)
        .fetch_one(&mut **tx)
        .await?
    {
        return Err(NONE);
    }
    let mut ids = [id, c.recipient];
    ids.sort();
    let mut accounts = [0i64; 2];
    for (n, owner) in ids.into_iter().enumerate() {
        accounts[n] = wallet::ensure_customer(tx, shop, owner)
            .await
            .map_err(|_| DOWN)?
    }
    sqlx::query(
        "SELECT id FROM ledger_accounts WHERE shop_id=$1 AND id=ANY($2) ORDER BY id FOR UPDATE",
    )
    .bind(shop)
    .bind(&accounts[..])
    .fetch_all(&mut **tx)
    .await?;
    if let Some(v) = completed(tx, &c, &key).await? {
        return Ok(v);
    }
    if now()? >= c.expires {
        return Err(Fail(409, "transfer_quote_expired"));
    }
    let valid:i64=sqlx::query_scalar("SELECT count(*) FROM customers WHERE shop_id=$1 AND id=ANY($2) AND NOT is_banned AND telegram_id>0").bind(shop).bind(&ids[..]).fetch_one(&mut **tx).await?;
    if valid != 2 {
        return Err(NONE);
    }
    let cfg = history::policy(tx, shop).await?;
    if cfg["currency"] != currency {
        return Err(INVALID);
    }
    check(tx, shop, id, c.amount, &cfg).await?;
    if ids[0] != id {
        accounts.reverse()
    }
    let journal = ledger::Journal {
        shop,
        kind: "transfer",
        key: &key,
        reference_type: Some("customer"),
        reference_id: Some(c.recipient),
        actor: Some(&format!("customer:{id}")),
        memo: Some(&format!("to customer {}", c.recipient)),
        reverses: None,
    };
    let post = ledger::post(
        tx,
        journal,
        &[(accounts[0], -c.amount), (accounts[1], c.amount)],
    )
    .await
    .map_err(|e| match e {
        ledger::Error::Rule(pauru_core::ledger::Error::Insufficient(..)) => FUNDS,
        _ => DOWN,
    })?;
    Ok(
        json!({"journal_id":post.id,"amount":c.amount,"replayed":!post.created,"balance":balance(tx,shop,id).await?}),
    )
}
