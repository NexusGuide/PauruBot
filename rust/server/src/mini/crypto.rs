use super::*;
use regex::Regex;
use std::sync::LazyLock;
static PATTERNS: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    [
        (
            "tron",
            r"(?i)tronscan\.org/(?:#/)?transaction/([a-f0-9]{64})",
        ),
        (
            "ton",
            r"(?i)tonviewer\.com/transaction/([a-z0-9_+/=-]{43,88})",
        ),
        ("ton", r"(?i)tonscan\.org/tx/([a-z0-9_+/=-]{43,88})"),
        ("tron", r"\b([a-fA-F0-9]{64})\b"),
        ("ton", r"\b([a-zA-Z0-9_-]{43,66})\b"),
    ]
    .into_iter()
    .map(|(k, re)| (k, Regex::new(re).unwrap()))
    .collect()
});
#[derive(serde::Deserialize)]
struct Claim {
    payment_id: Option<i64>,
    network: String,
    tx_input: String,
    #[serde(default)]
    sender_address: String,
    #[serde(default)]
    receipt_file_id: String,
    #[serde(default, rename = "expected_units")]
    _expected: u64,
    #[serde(default, rename = "received_units")]
    _received: u64,
    #[serde(default, rename = "iranian_exchange")]
    _exchange: bool,
}
pub(super) async fn submit(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    user: i64,
    body: Bytes,
) -> Result<Value> {
    let claim: Claim = serde_json::from_slice(&body).map_err(|_| BAD)?;
    if !matches!(
        claim.network.as_str(),
        "usdt_trc20" | "usdt_ton" | "trx" | "ton"
    ) || !(10..=400).contains(&claim.tx_input.chars().count())
        || claim.sender_address.chars().count() > 128
        || claim.receipt_file_id.chars().count() > 255
        || claim.sender_address.contains('\0')
        || claim.receipt_file_id.contains('\0')
    {
        return Err(BAD);
    }
    let enabled=sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM shop_settings WHERE shop_id=$1 AND key='crypto_manual_hash_enabled' AND value::jsonb='true')").bind(shop).fetch_one(&mut **tx).await?;
    if !enabled {
        return Err(Fail(403, "crypto_hash_disabled"));
    }
    let (hint, hash) = PATTERNS
        .iter()
        .find_map(|(hint, re)| Some((*hint, re.captures(claim.tx_input.trim())?.get(1)?.as_str())))
        .ok_or(Fail(422, "invalid_tx_hash"))?;
    let chain = if matches!(claim.network.as_str(), "ton" | "usdt_ton") {
        "ton"
    } else {
        hint
    };
    let expected = if let Some(pid) = claim.payment_id {
        sqlx::query_scalar::<_,i64>("SELECT coalesce(provider_amount,0)::bigint FROM payments WHERE id=$1 AND shop_id=$2 AND customer_id=$3 FOR SHARE").bind(pid).bind(shop).bind(user).fetch_optional(&mut **tx).await?.ok_or(Fail(404,"payment_not_found"))?
    } else {
        0
    };
    let id=sqlx::query_scalar::<_,i64>("INSERT INTO crypto_hash_claims(shop_id,customer_id,payment_id,network,chain,tx_hash,sender_address,receipt_file_id,expected_units,received_units,status,detail,created_at,updated_at)
 VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,0,'pending','',now(),now()) ON CONFLICT(chain,tx_hash) DO NOTHING RETURNING id::bigint")
 .bind(shop).bind(user).bind(claim.payment_id).bind(&claim.network).bind(chain).bind(hash).bind(claim.sender_address.trim()).bind(claim.receipt_file_id.trim()).bind(expected).fetch_optional(&mut **tx).await?.ok_or(Fail(409,"duplicate_tx_hash"))?;
    Ok(json!({"id":id,"tx_hash":hash,"chain":chain,"status":"pending"}))
}
