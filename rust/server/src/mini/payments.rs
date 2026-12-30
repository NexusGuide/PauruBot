use super::*;
const SELECT:&str="SELECT jsonb_build_object('id',p.id,'amount',p.amount,'provider',p.provider,'status',p.status,
'order_id',o.id,'expires_at',p.expires_at,'fulfilled',p.fulfilled_at IS NOT NULL,
'valid',p.status='pending' AND (p.expires_at IS NULL OR p.expires_at>now()) AND
(p.order_id IS NULL OR (o.status='pending' AND (o.expires_at IS NULL OR o.expires_at>now()))),
'uncertain',coalesce(p.meta->'order_attempt_v1'->>'state'='uncertain',false) OR coalesce(p.meta->'hosted_attempt_v1'->>'state'='uncertain',false),
'provider_ref',p.provider_ref,'snapshot',p.meta->'checkout_intent_v1')
FROM payments p LEFT JOIN orders o ON o.id=p.order_id AND o.shop_id=p.shop_id AND o.customer_id=p.customer_id
WHERE p.shop_id=$1 AND p.customer_id=$2";
fn link(value: &Value) -> Option<&str> {
    let s = value.as_str()?;
    if !s.get(..8)?.eq_ignore_ascii_case("https://")
        || s.chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return None;
    }
    let authority = s[8..].split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let url = reqwest::Url::parse(s).ok()?;
    (url.has_host() && url.username().is_empty() && url.password().is_none()).then_some(s)
}
fn resume(row: &Value) -> Option<Value> {
    let snap = &row["snapshot"];
    let saved = &snap["checkout"];
    if row["valid"] != true
        || row["uncertain"] == true
        || !saved.is_object()
        || snap["request"]["provider"] != row["provider"]
        || saved["provider_ref"] != row["provider_ref"]
    {
        return None;
    }
    let mut output =
        json!({"payment_id":row["id"],"provider":row["provider"],"amount":row["amount"]});
    let info = &saved["instructions"];
    match row["provider"].as_str()? {
        "stars" => return None,
        "card" => {
            let mut cards = Vec::new();
            for card in info["accounts"].as_array()? {
                let number = card["number"].as_str().filter(|n| !n.is_empty())?;
                cards.push(json!({"number":number,"holder":card["holder"].as_str().unwrap_or(""),"bank":card["bank"].as_str().unwrap_or("")}))
            }
            if cards.is_empty() {
                return None;
            }
            output["accounts"] = json!(cards)
        }
        _ if !info["network"].is_null() && info["network"] != "" => {
            let mut crypto = json!({});
            for key in ["network", "label", "address", "amount"] {
                crypto[key] = json!(info[key].as_str().filter(|s| !s.is_empty())?);
            }
            for key in ["memo", "expires_at"] {
                if !info[key].is_null() && !info[key].is_string() {
                    return None;
                }
                crypto[key] = info[key].clone()
            }
            output["crypto"] = crypto;
        }
        _ => output["redirect_url"] = json!(link(&saved["redirect_url"])?),
    }
    Some(output)
}
pub(super) async fn execute(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    payment: Option<i64>,
    op: Op,
    q: &HashMap<String, String>,
) -> Result<Value> {
    if let Some(pid) = payment {
        let row: Value = sqlx::query_scalar(&format!("{SELECT} AND p.id=$3"))
            .bind(shop)
            .bind(id)
            .bind(pid)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(Fail(404, "payment_not_found"))?;
        if op == Op::Resume {
            return Ok(
                json!({"payment":resume(&row).ok_or(Fail(409,"payment_resume_unavailable"))?}),
            );
        }
        return Ok(
            json!({"id":row["id"],"status":row["status"],"amount":row["amount"],"fulfilled":row["fulfilled"],"provider":row["provider"],"order_id":row["order_id"]}),
        );
    }
    let before = q
        .get("before")
        .map(|v| v.parse::<i64>().ok().filter(|n| *n > 0).ok_or(BAD))
        .transpose()?;
    let rows:Vec<Value>=sqlx::query_scalar(&format!("{SELECT} AND p.status IN ('created','pending','verifying') AND ($3::bigint IS NULL OR p.id<$3) ORDER BY p.id DESC LIMIT 21")).bind(shop).bind(id).bind(before).fetch_all(&mut **tx).await?;
    let next = (rows.len() > 20).then(|| rows[19]["id"].clone());
    let items=rows.iter().take(20).map(|p|{
 let action=if p["uncertain"]==true{"review"}else if resume(p).is_some(){"resume"}else{"status"};
 json!({"id":p["id"],"status":p["status"],"provider":p["provider"],"amount":p["amount"],"order_id":p["order_id"],"expires_at":p["expires_at"],"action":action})
 }).collect::<Vec<_>>();
    Ok(crate::timestamps::normalize(
        json!({"items":items,"next_before":next}),
    ))
}
#[test]
fn saved_redirects() {
    for url in [
        "https://user@host.test",
        "https:///host",
        "http://host",
        "https://host:99999",
        "https://host/x y",
    ] {
        assert_eq!(link(&json!(url)), None)
    }
    let mut row = json!({"valid":true,"provider":"hosted","provider_ref":"x","snapshot":{"request":{"provider":"hosted"},"checkout":{"provider_ref":"x","redirect_url":"https://pay.test/go","private":"hidden"}}});
    assert_eq!(resume(&row).unwrap()["redirect_url"], "https://pay.test/go");
    row["provider_ref"] = json!("changed");
    assert!(resume(&row).is_none());
}
