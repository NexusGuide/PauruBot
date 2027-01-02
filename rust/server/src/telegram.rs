//! Development Telegram ingress. Acknowledge only updates durably accepted by a native handler.
mod home;
mod review;
use super::*;
use crate::mini::channel::telegram;
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Path},
    http::HeaderMap,
    routing::post,
};
use pauru_server::{
    queue,
    webapp::{
        Identity, User,
        customer::{Admission, visit},
    },
};
use sha2::{Digest, Sha256};
use std::error::Error;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;
type Result<T> = std::result::Result<T, Box<dyn Error>>;
const UPDATE: &str = "bot_update";
pub(super) fn routes() -> Router<App> {
    if !matches!(
        env::var("ENVIRONMENT").as_deref(),
        Ok("test" | "development")
    ) || env::var("BOT_MODE").as_deref() != Ok("webhook")
        || env::var("PAURU_RUST_TELEGRAM").as_deref() != Ok("1")
    {
        return Router::new();
    }
    Router::new()
        .route("/api/telegram/webhook", post(root))
        .route("/api/telegram/webhook/{shop_id}", post(child))
        .layer(DefaultBodyLimit::max(1024 * 1024))
}
async fn root(State(app): State<App>, headers: HeaderMap, body: Bytes) -> Response {
    receive(&app, None, headers, body).await
}
async fn child(
    State(app): State<App>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    receive(&app, Some(id), headers, body).await
}
fn supported(v: &Value) -> bool {
    if let Some(text) = v["message"]["text"].as_str() {
        return matches!(text.trim(), "/start" | "/language" | "/help");
    }
    v["callback_query"]["data"]
        .as_str()
        .and_then(review::parse)
        .is_some()
        || matches!(
            v["callback_query"]["data"].as_str(),
            Some(
                "n:dismiss_notice:0"
                    | "n:help_home:0"
                    | "mn:guide"
                    | "mn:language"
                    | "l:fa"
                    | "l:en"
                    | "n:home:0"
            )
        )
        || v["callback_query"]["data"]
            .as_str()
            .and_then(|s| s.strip_prefix("n:help:"))
            .is_some_and(|s| s.parse::<usize>().is_ok())
}
async fn receive(app: &App, child: Option<i64>, headers: HeaderMap, body: Bytes) -> Response {
    let err = |status, reason: &str| (status, Json(json!({"error":reason}))).into_response();
    let missing = || err(StatusCode::NOT_FOUND, "not_found");
    let unavailable = || err(StatusCode::SERVICE_UNAVAILABLE, "unavailable");
    let shop=match sqlx::query_scalar::<_,i64>("SELECT id::bigint FROM shops WHERE status='active' AND
 (($1::bigint IS NULL AND parent_id IS NULL) OR (id=$1 AND bot_token_enc IS NOT NULL AND (reseller_profile_id IS NOT NULL OR own_account_id IS NOT NULL))) ORDER BY id LIMIT 1").bind(child).fetch_optional(&app.db).await{
 Ok(Some(id))=>id,Ok(None)=>return missing(),Err(_)=>return unavailable()};
    let token = match sessions::login::recovery::bot(app, shop).await {
        Ok(Some(t)) => t,
        Ok(None) => return missing(),
        Err(_) => return unavailable(),
    };
    let mut hash = Sha256::new();
    hash.update(b"webhook:");
    hash.update(token.as_bytes());
    let expected = format!("{:x}", hash.finalize());
    if !headers
        .get("x-telegram-bot-api-secret-token")
        .is_some_and(|h| bool::from(h.as_bytes().ct_eq(&expected.as_bytes()[..48])))
    {
        return err(StatusCode::FORBIDDEN, "forbidden");
    }
    let invalid = || err(StatusCode::BAD_REQUEST, "bad_update");
    let Ok(data) = serde_json::from_slice::<Value>(&body) else {
        return invalid();
    };
    let Some(id) = data["update_id"].as_u64() else {
        return invalid();
    };
    if !supported(&data) {
        return err(StatusCode::SERVICE_UNAVAILABLE, "unsupported_update");
    }
    let msg = data.get("callback_query").unwrap_or(&data["message"]);
    if serde_json::from_value::<User>(msg["from"].clone()).is_err()
        || msg["from"]["id"].as_i64().is_none_or(|v| v <= 0)
    {
        return invalid();
    }
    let Ok(cipher) = management::stock::secret_cipher(b"telegram-update") else {
        return unavailable();
    };
    let bot = token.split(':').next().unwrap_or_default();
    let payload = json!({"enc":cipher.encrypt(&body),"bot":bot});
    let dedupe = format!("tg:{shop}:{bot}:{id}");
    let Ok(mut tx) = app.db.begin().await else {
        return unavailable();
    };
    if sqlx::query("SET TRANSACTION READ WRITE")
        .execute(&mut *tx)
        .await
        .is_err()
        || queue::enqueue(
            &mut tx,
            queue::Job {
                shop: Some(shop),
                queue: "telegram",
                kind: UPDATE,
                payload: &payload,
                dedupe: Some(&dedupe),
                maximum: 8,
                delay_seconds: 0.,
            },
            None,
        )
        .await
        .is_err()
        || tx.commit().await.is_err()
    {
        return unavailable();
    }
    Json(json!({"ok":true})).into_response()
}
fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
async fn handle(app: &App, client: &reqwest::Client, job: &queue::Claim) -> Result<()> {
    let shop = job.shop.ok_or("missing shop")?;
    let cipher = management::stock::secret_cipher(b"telegram-update").map_err(|_| "missing key")?;
    let raw = Zeroizing::new(
        cipher
            .decrypt(job.payload["enc"].as_str().ok_or("missing update")?)
            .map_err(|_| "invalid update")?,
    );
    let data: Value = serde_json::from_slice(&raw)?;
    let Some(token) = sessions::login::recovery::bot(app, shop)
        .await
        .map_err(|_| "missing credentials")?
    else {
        return Ok(());
    };
    let bot = token.split(':').next().unwrap_or_default();
    if job.payload["bot"] != bot {
        return Ok(());
    }
    let bot_id = bot.parse::<i64>()?;
    let callback = data.get("callback_query");
    let event = callback.unwrap_or(&data["message"]);
    let user: User = serde_json::from_value(event["from"].clone())?;
    let msg = callback.map_or(event, |c| &c["message"]);
    if msg["chat"]["type"] != "private" || msg["chat"]["id"] != user.id {
        return Ok(());
    }
    let chat = user.id;
    let who = Identity { shop, user, token };
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION READ WRITE")
        .execute(&mut *tx)
        .await?;
    let owners = env::var("OWNER_TELEGRAM_IDS")
        .unwrap_or_default()
        .split([',', ';'])
        .filter_map(|s| s.trim().parse().ok())
        .collect::<Vec<_>>();
    let Admission::Allowed(mut account) = visit(&mut tx, &who, &owners).await? else {
        tx.commit().await?;
        return Ok(());
    };
    let cfg=sqlx::query_scalar::<_,Value>("SELECT coalesce((SELECT jsonb_object_agg(key,value) FROM shop_settings WHERE shop_id=$1 AND key IN ('help_items','record_delete_button','languages','menu_layout','button_styles','menu_mode','menu_cleanup','menu_restart_row','keyboard_restart','menu_persistent','keyboard_persistent','trial_enabled','trial_hide_after_use','referral_enabled','download_apps','wheel_enabled','lottery_enabled','panel_accounts_enabled','miniapp_enabled','start_decorations','start_reaction','start_big_reaction','start_media_enabled','start_media','start_effect','partner_watermark','shop_name','support_username')),'{}')
     ||jsonb_build_object('own_bot',s.own_account_id IS NOT NULL OR s.own_mode='partner_panels','title',s.title,
     'trial_used',EXISTS(SELECT FROM trial_grants WHERE shop_id=s.id AND customer_id=$2 AND generation=coalesce((SELECT (value#>>'{}')::int FROM shop_settings WHERE shop_id=s.id AND key='trial_generation'),1)))
     FROM shops s WHERE s.id=$1").bind(shop).bind(account.id).fetch_one(&mut *tx).await?;
    let action = event["data"].as_str().unwrap_or_default();
    let cmd = event["text"].as_str().unwrap_or_default().trim();
    if callback.is_some() && msg["from"]["id"] != bot_id {
        return Ok(());
    }
    let mut changed = false;
    if let Some(code) = action.strip_prefix("l:")
        && cfg["own_bot"] != true
        && home::languages(&cfg).contains(&code)
    {
        sqlx::query("UPDATE customers SET locale=$1 WHERE id=$2 AND shop_id=$3")
            .bind(code)
            .bind(account.id)
            .bind(shop)
            .execute(&mut *tx)
            .await?;
        account.locale = code.to_owned();
        changed = true;
    }
    if cmd == "/start" {
        sqlx::query("UPDATE customers SET broadcast_unreachable=false WHERE id=$1 AND shop_id=$2")
            .bind(account.id)
            .bind(shop)
            .execute(&mut *tx)
            .await?;
    }
    let review = if let Some(decision) = callback.and_then(|_| review::parse(action)) {
        Some(review::decide(&mut tx, shop, chat, owners.contains(&chat), decision).await?)
    } else {
        None
    };
    let labels=sqlx::query_scalar::<_,Value>("SELECT coalesce((SELECT jsonb_object_agg(key,value) FROM bot_texts WHERE shop_id=$1 AND locale=$2),'{}')||coalesce((SELECT jsonb_object_agg(text_key,temporary_value) FROM temporary_bot_texts WHERE shop_id=$1 AND lang=$2 AND expires_at>now()),'{}')").bind(shop).bind(&account.locale).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    let t = |k: &str| {
        let raw = labels[k]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| pauru_core::messages::lookup(&account.locale, k));
        pauru_core::messages::render(raw, |v| {
            Some(match v {
                "name" | "first_name" => esc(who.user.first_name.as_deref().unwrap_or_default()),
                "username" => esc(who.user.username.as_deref().unwrap_or_default()),
                "shop" => esc(cfg["shop_name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or_else(|| cfg["title"].as_str())
                    .unwrap_or("PauruBot")),
                "support" => esc(cfg["support_username"].as_str().unwrap_or_default()),
                _ => format!("{{{v}}}"),
            })
        })
        .unwrap_or_else(|| raw.to_string())
    };
    if let Some(decision) = review {
        decision.answer(client, &who, event, &t).await;
        return Ok(());
    }
    let home = home::Home {
        app,
        client,
        who: &who,
        cfg: &cfg,
        staff: account.exempt,
    };
    if cmd == "/start" {
        return home.send(&t, Some(msg), "welcome").await;
    }
    if action == "n:home:0" || action.starts_with("l:") {
        let mut answer = json!({"callback_query_id":event["id"]});
        if changed {
            answer["text"] = json!(t("language_changed"));
        }
        telegram(client, &who.token, "answerCallbackQuery", answer).await;
        if changed || action == "n:home:0" {
            home.send(&t, None, "welcome").await?;
        }
        return Ok(());
    }
    if cmd == "/language" || action == "mn:language" {
        if callback.is_some() {
            telegram(
                client,
                &who.token,
                "answerCallbackQuery",
                json!({"callback_query_id":event["id"]}),
            )
            .await;
        }
        let languages = home::languages(&cfg);
        if cfg["own_bot"] == true || languages.len() < 2 {
            return home.send(&t, None, "unknown_command").await;
        }
        let rows=languages.chunks(2).map(|row|row.iter().map(|lang|json!({"text":t(&format!("lang_{lang}")),"callback_data":format!("l:{lang}")})).collect::<Vec<_>>()).collect::<Vec<_>>();
        telegram(client,&who.token,"sendMessage",json!({"chat_id":chat,"text":t("choose_language"),"reply_markup":{"inline_keyboard":rows}})).await.ok_or("language failed")?;
        return Ok(());
    }
    let mut rows = vec![];
    let mut text = t("guide_text");
    let items = cfg["help_items"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();

    if let Some(c) = callback {
        let mut answer = json!({"callback_query_id":c["id"]});
        let own = msg["from"]["id"] == bot_id;
        if action == "n:dismiss_notice:0" {
            if !own
                || cfg["record_delete_button"] != true
                || telegram(
                    client,
                    &who.token,
                    "deleteMessage",
                    json!({"chat_id":chat,"message_id":msg["message_id"]}),
                )
                .await
                    != Some(json!(true))
            {
                answer["show_alert"] = json!(true);
                answer["text"] = json!(t("notice_delete_failed"));
            }
            telegram(client, &who.token, "answerCallbackQuery", answer).await;
            return Ok(());
        }
        telegram(client, &who.token, "answerCallbackQuery", answer).await;
        if !own {
            return Ok(());
        }
    }
    if let Some(index) = action.strip_prefix("n:help:") {
        let Some(item) = items.get(index.parse::<usize>()?) else {
            return Ok(());
        };
        text = format!(
            "<b>{}</b>\n\n{}",
            esc(item["title"].as_str().unwrap_or_default()),
            esc(item["text"].as_str().unwrap_or_default())
        );
        if let Some(url) = item["url"].as_str().filter(|s| !s.is_empty()) {
            rows.push(json!([{"text":t("btn_open_link"),"url":url}]));
        }
        rows.push(json!([{"text":t("btn_back"),"callback_data":"n:help_home:0"}]));
    } else {
        for (i, item) in items.iter().enumerate() {
            let mut b = json!({"text":item["title"]});
            if item["text"].as_str().is_some_and(|v| !v.is_empty()) {
                b["callback_data"] = json!(format!("n:help:{i}"))
            } else {
                b["url"] = item["url"].clone()
            }
            rows.push(json!([b]));
        }
    }
    let mut payload =
        json!({"chat_id":chat,"text":text,"parse_mode":"HTML","disable_web_page_preview":true});
    if !rows.is_empty() {
        payload["reply_markup"] = json!({"inline_keyboard":rows});
    }
    let method = if callback.is_some() {
        payload["message_id"] = msg["message_id"].clone();
        "editMessageText"
    } else {
        "sendMessage"
    };
    telegram(client, &who.token, method, payload)
        .await
        .ok_or("telegram unavailable")?;
    Ok(())
}

pub(super) async fn run(app: &App, once: bool) -> Result<()> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(8))
        .build()?;
    loop {
        let mut tx = app.db.begin().await?;
        sqlx::query("SET TRANSACTION READ WRITE")
            .execute(&mut *tx)
            .await?;
        let jobs = queue::claim_matching(&mut tx, "telegram", Some(&[UPDATE]), 1, 90).await?;
        tx.commit().await?;
        if let Some(job) = jobs.first() {
            let outcome = timeout(Duration::from_secs(40), handle(app, &client, job)).await;
            let mut tx = app.db.begin().await?;
            sqlx::query("SET TRANSACTION READ WRITE")
                .execute(&mut *tx)
                .await?;
            if matches!(outcome, Ok(Ok(()))) {
                job.complete(&mut tx).await?;
            } else {
                job.fail(&mut tx, "telegram update failed", true, 0., 1.)
                    .await?;
            }
            tx.commit().await?;
        } else if !once {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        if once {
            return Ok(());
        }
    }
}
