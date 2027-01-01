use super::*;

pub(super) async fn execute(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let broadcast = r.op == NotifyOwners;
    let text = r.body["text"]
        .as_str()
        .filter(|v| !v.is_empty() && v.chars().count() <= if broadcast { 3500 } else { 4000 })
        .ok_or(Failure::Invalid(vec!["text"]))?;
    let mut kind = "all";
    let mut customer = None;
    let targets: Vec<i64> = if broadcast {
        if let Some(raw) = r.body.get("kind_filter") {
            kind = raw
                .as_str()
                .filter(|s| matches!(*s, "all" | "partner" | "own" | "reseller"))
                .ok_or(Failure::Invalid(vec!["kind_filter"]))?;
        }
        sqlx::query_scalar("SELECT DISTINCT c.telegram_id::bigint FROM shops s
 LEFT JOIN panel_accounts a ON a.id=s.own_account_id AND a.shop_id=s.parent_id
 LEFT JOIN reseller_profiles p ON p.id=s.reseller_profile_id AND p.shop_id=s.parent_id
 JOIN customers c ON c.shop_id=s.parent_id AND c.id=coalesce(s.own_owner_customer_id,a.customer_id,p.customer_id)
 WHERE s.parent_id=$1 AND c.telegram_id<>0 AND ($2='all' OR $2=CASE WHEN s.own_mode='partner_panels' THEN 'partner' WHEN s.own_account_id IS NOT NULL THEN 'own' ELSE 'reseller' END)
 ORDER BY 1").bind(c.shop).bind(kind).fetch_all(&mut *c.db).await?
    } else {
        customer = r.id;
        vec![
            sqlx::query_scalar(
                "SELECT telegram_id::bigint FROM customers WHERE shop_id=$1 AND id=$2",
            )
            .bind(c.shop)
            .bind(customer)
            .fetch_optional(&mut *c.db)
            .await?
            .ok_or(Failure::NotFound)?,
        ]
    };
    let mut sent = 0usize;
    if let Some(token) = sessions::login::recovery::bot(r.app, c.shop).await? {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .map_err(|_| Failure::Unavailable)?;
        let message = if broadcast {
            text.to_owned()
        } else {
            text.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        };
        for &chat in &targets {
            if chat <= -1_000_000_000_000_000 {
                continue;
            }
            if crate::mini::channel::telegram(
                &client,
                &token,
                "sendMessage",
                json!({"chat_id":chat,"text":message,"parse_mode":"HTML"}),
            )
            .await
            .is_some()
            {
                sent += 1
            } else if !broadcast {
                return Err(Failure::Conflict("undeliverable"));
            }
        }
    }
    if !broadcast {
        c.audit("customer.message", "customer", customer, None, None)
            .await?;
        return Ok(json!({"ok":true}));
    }
    let result = json!({"targeted":targets.len(),"sent":sent,"failed":targets.len()-sent});
    let mut after = result.clone();
    after["kind_filter"] = json!(kind);
    c.audit(
        "partner_network.broadcast_owners",
        "shop",
        Some(c.shop),
        None,
        Some(after),
    )
    .await?;
    Ok(result)
}
