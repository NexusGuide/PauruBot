use super::*;
use crate::mini::channel::telegram;
use sha2::{Digest, Sha256};

async fn target(c: &mut Context<'_>, r: Request<'_>) -> Result<(i64, i64)> {
    let (sql, id, code) = match r.op {
        PartnerHook | PointPartner => (
            "SELECT s.id::bigint,s.bot_token_enc IS NOT NULL FROM shops s JOIN partner_bot_configs p ON p.shop_id=s.id AND p.parent_shop_id=s.parent_id WHERE s.parent_id=$1 AND s.id=$2",
            r.id,
            None,
        ),
        OwnHook | PointOwn => (
            "SELECT s.id::bigint,s.bot_token_enc IS NOT NULL FROM shops s JOIN panel_accounts a ON a.id=s.own_account_id AND a.shop_id=s.parent_id WHERE s.parent_id=$1 AND a.customer_id=$2 ORDER BY s.id LIMIT 1",
            r.id,
            Some("own_bot_not_connected"),
        ),
        _ => (
            "SELECT s.id::bigint,s.bot_token_enc IS NOT NULL FROM reseller_profiles p LEFT JOIN shops s ON s.reseller_profile_id=p.id AND s.parent_id=p.shop_id WHERE p.shop_id=$1 AND p.id=$2",
            if matches!(r.op, MyHook | PointMine) {
                r.report_profile
            } else {
                r.id
            },
            Some("reseller_bot_not_connected"),
        ),
    };
    let id = id.ok_or(Failure::NotFound)?;
    let (child, connected): (Option<i64>, bool) = sqlx::query_as(sql)
        .bind(c.shop)
        .bind(id)
        .fetch_optional(&mut *c.db)
        .await?
        .ok_or(Failure::NotFound)?;
    if !connected && let Some(code) = code {
        return Err(Failure::HttpError(422, code));
    }
    Ok((child.ok_or(Failure::NotFound)?, id))
}
fn payload(token: &str, url: &str) -> Value {
    let mut hash = Sha256::new();
    hash.update(b"webhook:");
    hash.update(token.as_bytes());
    let digest = format!("{:x}", hash.finalize());
    json!({"url":url,"secret_token":&digest[..48],"drop_pending_updates":false,"allowed_updates":["business_connection","business_message","callback_query","channel_post","chat_member","message","my_chat_member","pre_checkout_query"]})
}
async fn point(client: &reqwest::Client, token: &str, url: Option<&str>) -> Result<()> {
    let failed = Failure::HttpError(502, "telegram_unavailable");
    if let Some(url) = url
        && telegram(client, token, "setWebhook", payload(token, url)).await != Some(json!(true))
    {
        return Err(failed);
    }
    for (language, descriptions) in [
        (
            Some("fa"),
            [
                "منوی اصلی",
                "راهنما",
                "تغییر زبان",
                "تنظیم دریافت تبلیغات",
                "تنظیمات پیشرفته",
                "ساخت QR از متن",
            ],
        ),
        (
            None,
            [
                "Main menu",
                "Guide",
                "Change language",
                "Advertising preference",
                "Advanced settings",
                "Create QR from text",
            ],
        ),
    ] {
        let commands = ["start", "help", "language", "marketing", "advanced", "qr"]
            .into_iter()
            .zip(descriptions)
            .map(|(command, description)| json!({"command":command,"description":description}))
            .collect::<Vec<_>>();
        let mut body = json!({"commands":commands});
        if let Some(lang) = language {
            body["language_code"] = json!(lang)
        }
        if telegram(client, token, "setMyCommands", body).await != Some(json!(true)) {
            return Err(failed);
        }
    }
    Ok(())
}

pub(super) async fn execute(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let (child, id) = target(c, r).await?;
    let webhook = std::env::var("BOT_MODE").as_deref() == Ok("webhook");
    let expected = webhook.then(|| {
        format!(
            "{}/api/telegram/webhook/{child}",
            std::env::var("PUBLIC_URL")
                .unwrap_or_default()
                .trim_end_matches('/')
        )
    });
    let token = sessions::login::recovery::bot(r.app, child).await?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(4))
        .build()
        .map_err(|_| Failure::Unavailable)?;
    if r.writes() {
        if let Some(token) = &token {
            point(&client, token, expected.as_deref()).await?;
        }
        let (action, entity, after) = match r.op {
            PointPartner => ("partner_bot.webhook_repoint", "shop", json!({})),
            PointOwn => (
                "own_bot.webhook_repoint",
                "customer",
                json!({"shop_id":child}),
            ),
            _ => (
                "reseller_bot.webhook_repoint",
                "reseller_profile",
                json!({"shop_id":child}),
            ),
        };
        c.audit(action, entity, Some(id), None, Some(after)).await?;
    }
    let info = if let Some(token) = &token {
        telegram(&client, token, "getWebhookInfo", json!({})).await
    } else {
        None
    };
    let error = if token.is_none() {
        Some("bot_not_connected")
    } else if info.is_none() {
        Some("telegram_unavailable")
    } else {
        None
    };
    let info = info.unwrap_or_default();
    let url = info["url"].as_str().unwrap_or_default();
    let matches = error.is_none() && url == expected.as_deref().unwrap_or_default();
    let date: Option<String> = if let Some(t) = info["last_error_date"].as_i64() {
        sqlx::query_scalar("SELECT to_char(to_timestamp($1) AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS')||'+00:00'").bind(t as f64).fetch_one(&mut *c.db).await?
    } else {
        None
    };
    Ok(
        json!({"ok":matches && info["last_error_message"].as_str().is_none_or(str::is_empty),"bot_mode":if webhook{"webhook"}else{"polling"},"expected_url":expected,"url":url,"matches":matches,"pending_update_count":info["pending_update_count"].as_i64().unwrap_or_default(),"last_error_date":date,"last_error_message":info["last_error_message"],"error":error}),
    )
}

#[test]
fn webhook_payload_matches_dispatcher() {
    let url = "https://example.invalid/api/telegram/webhook/17";
    let body = payload("fixture", url);
    assert_eq!(body["url"], url);
    assert_eq!(
        body["secret_token"],
        "b6071dacd735aa5fa2c86b1c5f60da59fe3d35964a7533c1"
    );
    assert_eq!(body["drop_pending_updates"], false);
    assert_eq!(body["allowed_updates"].as_array().unwrap().len(), 8);
    assert_ne!(
        body["secret_token"],
        payload("different", url)["secret_token"]
    );
}
