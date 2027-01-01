use super::*;

pub(super) async fn enabled(tx: &mut Transaction<'_, Postgres>, shop: i64) -> Result<bool> {
    Ok(sqlx::query_scalar("SELECT parent_id IS NULL OR coalesce(
 (SELECT (value->>'forced_join')::boolean FROM shop_settings WHERE shop_id=s.id AND key='child_bot_features' AND jsonb_typeof(value::jsonb->'forced_join')='boolean'),
 (SELECT (value->>'forced_join')::boolean FROM shop_settings WHERE shop_id=s.parent_id AND key='child_bot_default_features' AND jsonb_typeof(value::jsonb->'forced_join')='boolean'),true)
 FROM shops s WHERE s.id=$1").bind(shop).fetch_one(&mut **tx).await?)
}

pub(crate) fn target(raw: &str) -> Result<(Value, &str)> {
    let (name, link) = raw.split_once('|').unwrap_or((raw, ""));
    let name = name.trim();
    if name.is_empty() {
        return Err(Fail(422, "channel_not_found"));
    }
    let valid = |s: &str| {
        s.strip_prefix("https://t.me/").is_some_and(|t| {
            t.len() >= 4
                && t.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_+/=-".contains(&b))
        })
    };
    let link = if valid(link.trim()) {
        link.trim()
    } else if link.trim().is_empty() && valid(name) && name.contains("/+") {
        name
    } else {
        ""
    };
    let name = if ["https://t.me/", "http://t.me/", "tg://"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
    {
        name.trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or("")
            .split('?')
            .next()
            .unwrap_or("")
    } else {
        name
    };
    let digits = name.strip_prefix('-').unwrap_or(name);
    let chat = if (5..=20).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()) {
        json!(
            name.parse::<i64>()
                .map_err(|_| Fail(422, "channel_not_found"))?
        )
    } else if name.len() >= 4 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        json!(format!("@{name}"))
    } else {
        json!(name)
    };
    Ok((chat, link))
}
pub(crate) fn telegram_url(token: &str, method: &str) -> Option<String> {
    let url = format!("https://api.telegram.org/bot{token}/{method}");
    // Only the exact synthetic bot can reach the local contract-test server.
    #[cfg(debug_assertions)]
    let url = if token == "0:local-fixture" && std::env::var("ENVIRONMENT").as_deref() == Ok("test")
    {
        let port = std::env::var("PAURU_TEST_TELEGRAM_PORT")
            .ok()?
            .parse::<u16>()
            .ok()?;
        format!("http://127.0.0.1:{port}/{method}")
    } else {
        url
    };
    Some(url)
}
pub(crate) async fn telegram(
    client: &reqwest::Client,
    token: &str,
    method: &str,
    data: Value,
) -> Option<Value> {
    let url = telegram_url(token, method)?;
    let resp = client
        .post(url)
        .json(&data)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let mut body: Value = resp.json().await.ok()?;
    (body["ok"] == true).then(|| body["result"].take())
}
async fn resolve(who: &Identity, raw: &str) -> Result<(String, String, String)> {
    let (chat, invite) = target(raw)?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| DOWN)?;
    let info = telegram(&client, &who.token, "getChat", json!({"chat_id":chat}))
        .await
        .ok_or(Fail(422, "channel_not_found"))?;
    let id = info["id"].as_i64().ok_or(DOWN)?;
    let me = telegram(&client, &who.token, "getMe", json!({}))
        .await
        .and_then(|m| m["id"].as_i64())
        .ok_or(Fail(503, "bot_stopped"))?;
    let member = telegram(
        &client,
        &who.token,
        "getChatMember",
        json!({"chat_id":id,"user_id":me}),
    )
    .await
    .unwrap_or_default();
    if !matches!(member["status"].as_str(), Some("creator" | "administrator")) {
        return Err(Fail(422, "bot_not_admin"));
    }
    let url = if invite.is_empty() {
        format!(
            "https://t.me/{}",
            info["username"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or(Fail(422, "link_required"))?
        )
    } else {
        invite.to_owned()
    };
    let chat = id.to_string();
    let title = info["title"]
        .as_str()
        .filter(|v| !v.is_empty())
        .unwrap_or(&chat)
        .chars()
        .take(96)
        .collect();
    Ok((chat, title, url.chars().take(255).collect()))
}

pub(super) async fn write(
    tx: &mut Transaction<'_, Postgres>,
    who: &Identity,
    staff: i64,
    op: Op,
    row: i64,
    body: Bytes,
) -> Result<Value> {
    let shop = who.shop;
    if op != Op::RemoveChannel && !enabled(tx, shop).await? {
        return Err(Fail(403, "feature_locked_by_parent"));
    }
    let missing = Fail(404, "channel_not_found");
    let (id, action, after, output) = match op {
        Op::RemoveChannel => {
            sqlx::query("DELETE FROM forced_channels WHERE shop_id=$1 AND id=$2 RETURNING id")
                .bind(shop)
                .bind(row)
                .fetch_optional(&mut **tx)
                .await?
                .ok_or(missing)?;
            (row, "own.channel.remove", None, json!({"deleted":true}))
        }
        Op::SetChannel => {
            let raw: Value = serde_json::from_slice(&body).map_err(|_| BAD)?;
            let active = raw["is_active"].as_bool().ok_or(BAD)?;
            let item:Value=sqlx::query_scalar("UPDATE forced_channels SET is_active=$3 WHERE shop_id=$1 AND id=$2 RETURNING json_build_object('id',id,'title',title,'url',url,'is_active',is_active)").bind(shop).bind(row).bind(active).fetch_optional(&mut **tx).await?.ok_or(missing)?;
            (
                row,
                "own.channel.set",
                Some(json!({"is_active":active})),
                json!({"channel":item}),
            )
        }
        Op::AddChannel => {
            let raw: Value = serde_json::from_slice(&body).map_err(|_| BAD)?;
            let name = raw["channel"]
                .as_str()
                .filter(|s| (2..=300).contains(&s.chars().count()))
                .ok_or(BAD)?;
            let (chat, title, url) = resolve(who, name).await?;
            sqlx::query("SELECT id FROM shops WHERE id=$1 FOR UPDATE NOWAIT")
                .bind(shop)
                .fetch_one(&mut **tx)
                .await?;
            let count: i64 =
                sqlx::query_scalar("SELECT count(*) FROM forced_channels WHERE shop_id=$1")
                    .bind(shop)
                    .fetch_one(&mut **tx)
                    .await?;
            if count >= 5 {
                return Err(Fail(422, "channel_limit"));
            }
            let id:i64=sqlx::query_scalar("INSERT INTO forced_channels(shop_id,chat_id,title,url,is_active,sort,created_at) VALUES($1,$2,$3,$4,true,0,now()) ON CONFLICT(shop_id,chat_id) DO NOTHING RETURNING id::bigint").bind(shop).bind(&chat).bind(&title).bind(&url).fetch_optional(&mut **tx).await?.ok_or(Fail(409,"channel_exists"))?;
            (
                id,
                "own.channel.add",
                Some(json!({"chat_id":chat,"title":title})),
                json!({"channel":{"id":id,"title":title,"url":url,"is_active":true}}),
            )
        }
        _ => return Err(BAD),
    };
    sqlx::query("INSERT INTO audit_log(shop_id,actor_type,actor_id,action,entity,entity_id,after,ip,created_at) VALUES($1,'staff',$2,$3,'channel',$4,$5,'telegram-webapp',now())").bind(shop).bind(staff).bind(action).bind(id).bind(after).execute(&mut **tx).await?;
    Ok(output)
}
#[test]
fn telegram_targets() {
    assert_eq!(
        target("https://t.me/test_channel?x=1").unwrap().0,
        "@test_channel"
    );
    assert_eq!(
        target("-100123 | https://t.me/+abcd").unwrap(),
        (json!(-100123), "https://t.me/+abcd")
    );
    assert_eq!(target("test | https://example.org").unwrap().1, "");
}
