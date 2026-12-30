use super::*;

pub(super) async fn execute(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    op: Op,
    query: &HashMap<String, String>,
    body: Bytes,
) -> Result<Value> {
    if op == Op::History {
        let before = query
            .get("before")
            .map(|v| v.parse::<i64>())
            .transpose()
            .map_err(|_| BAD)?;
        let items:Vec<Value>=sqlx::query_scalar("SELECT json_build_object(
            'id',e.id,'amount',e.amount,'balance_after',e.balance_after,
            'kind',CASE WHEN j.kind LIKE 'reversal:%' THEN 'reversal' ELSE split_part(j.kind,':',-1) END,
            'created_at',e.created_at)
            FROM ledger_accounts a JOIN ledger_entries e ON e.account_id=a.id
            JOIN ledger_journals j ON j.id=e.journal_id AND j.shop_id=a.shop_id
            WHERE a.shop_id=$1 AND a.customer_id=$2 AND ($3::bigint IS NULL OR e.id<$3)
            ORDER BY e.id DESC LIMIT 20").bind(shop).bind(id).bind(before).fetch_all(&mut **tx).await?;
        return Ok(crate::timestamps::normalize(json!({"items":items})));
    }
    let input: Value = serde_json::from_slice(&body).map_err(|_| BAD)?;
    if input.as_object().map(|o| o.len()) != Some(1) {
        return Err(BAD);
    }
    if op == Op::Locale {
        let locale = input["locale"]
            .as_str()
            .filter(|v| v.chars().count() <= 8)
            .ok_or(BAD)?;
        let allowed: bool = sqlx::query_scalar(
            "SELECT NOT (parent_id IS NOT NULL AND
            (own_account_id IS NOT NULL OR coalesce(own_mode='partner_panels',false))) AND
            coalesce((SELECT value::jsonb FROM shop_settings WHERE shop_id=$1 AND key='languages'),
            '[\"fa\",\"en\"]'::jsonb) ? $2 FROM shops WHERE id=$1",
        )
        .bind(shop)
        .bind(locale)
        .fetch_one(&mut **tx)
        .await?;
        if !allowed {
            return Err(Fail(400, "unsupported_locale"));
        }
        sqlx::query("UPDATE customers SET locale=$3 WHERE shop_id=$1 AND id=$2")
            .bind(shop)
            .bind(id)
            .bind(locale)
            .execute(&mut **tx)
            .await?;
        return Ok(input);
    }
    let marketing = op == Op::Marketing;
    let key = if marketing {
        "marketing_opt_out"
    } else {
        "alerts_muted"
    };
    let flag = input[key].as_bool().ok_or(BAD)?;
    let mut previous:Value=sqlx::query_scalar(if marketing{
        "SELECT json_build_object('marketing_opt_out',marketing_opt_out,'changed_at',marketing_changed_at) FROM customers WHERE shop_id=$1 AND id=$2 FOR UPDATE"
    }else{
        "SELECT json_build_object('alerts_muted',alerts_muted) FROM customers WHERE shop_id=$1 AND id=$2 FOR UPDATE"
    }).bind(shop).bind(id).fetch_one(&mut **tx).await?;
    crate::timestamps::row(&mut previous);
    if previous[key] == flag && (!marketing || !previous["changed_at"].is_null()) {
        return Ok(previous);
    }
    let mut next:Value=sqlx::query_scalar(if marketing{
        "UPDATE customers SET marketing_opt_out=$3,marketing_changed_at=clock_timestamp(),marketing_change_source='miniapp'
          WHERE shop_id=$1 AND id=$2 RETURNING json_build_object('marketing_opt_out',marketing_opt_out,'changed_at',marketing_changed_at)"
    }else{
        "UPDATE customers SET alerts_muted=$3 WHERE shop_id=$1 AND id=$2 RETURNING json_build_object('alerts_muted',alerts_muted)"
    }).bind(shop).bind(id).bind(flag).fetch_one(&mut **tx).await?;
    crate::timestamps::row(&mut next);
    let mut after = next.clone();
    if marketing {
        after["source"] = json!("miniapp");
    }
    sqlx::query("INSERT INTO audit_log(shop_id,actor_type,actor_id,action,entity,entity_id,before,after,created_at)
        VALUES($1,'customer',$2,$3,'customer',$2,$4,$5,now())")
        .bind(shop).bind(id).bind(if marketing{"customer.marketing_preference"}else{"customer.alert_preferences"})
        .bind(previous).bind(after).execute(&mut **tx).await?;
    Ok(next)
}

pub(super) fn display<'a>(title: &'a str, cfg: &Value) -> &'a str {
    if cfg["location_show_prefix"] != false {
        return title;
    }
    cfg["location_prefixes"]
        .as_str()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty() && title.starts_with(p))
        .max_by_key(|p| p.len())
        .map(|p| title[p.len()..].trim())
        .filter(|v| !v.is_empty())
        .unwrap_or(title)
}

pub(super) async fn groups(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    customer: &Account,
) -> Result<Value> {
    let mut groups:Vec<Value>=sqlx::query_scalar("SELECT json_build_object('id',coalesce(l.id,0),'title',l.title,'flag',l.flag,'count',count(*))
        FROM services s JOIN panels p ON p.id=s.panel_id
        LEFT JOIN locations l ON l.id=p.location_id AND l.shop_id=p.shop_id
        WHERE s.shop_id=$1 AND s.customer_id=$2 AND s.status<>'deleted'
        GROUP BY l.id,l.title,l.flag ORDER BY l.id IS NULL,l.title COLLATE \"C\",l.id")
        .bind(shop).bind(customer.id).fetch_all(&mut **tx).await?;
    for g in &mut groups {
        if let Some(title) = g["title"].as_str() {
            g["title"] = json!(display(title, &customer.settings));
        }
    }
    Ok(json!({"groups":groups}))
}
#[test]
fn location_prefixes() {
    let cfg = json!({"location_show_prefix":false,"location_prefixes":"تهران, تهران یک"});
    assert_eq!(display("تهران یک غرب", &cfg), "غرب");
    assert_eq!(display("تهران یک", &cfg), "تهران یک");
    assert_eq!(display("تهران غرب", &json!({})), "تهران غرب");
}
