use super::*;
use crate::mini::channel::{target, telegram};
use pauru_core::messages::{catalog, lookup, render};
use redis::AsyncCommands;
use std::collections::BTreeSet;
use zeroize::Zeroizing;
struct Bot {
    client: reqwest::Client,
    token: Option<Zeroizing<String>>,
}
impl Bot {
    async fn call(&self, method: &str, data: Value) -> Option<Value> {
        telegram(&self.client, self.token.as_ref()?, method, data).await
    }
    async fn resolve(&self, raw: &str) -> std::result::Result<Value, &'static str> {
        if self.token.is_none() {
            return Err("bot_stopped");
        }
        let (chat, _) = target(raw).map_err(|_| "channel_not_found")?;
        let info = self
            .call("getChat", json!({"chat_id":chat}))
            .await
            .ok_or("channel_not_found")?;
        let id = info["id"].as_i64().ok_or("channel_not_found")?;
        let me = self
            .call("getMe", json!({}))
            .await
            .and_then(|m| m["id"].as_i64())
            .ok_or("bot_stopped")?;
        let member = self
            .call("getChatMember", json!({"chat_id":id,"user_id":me}))
            .await
            .unwrap_or_default();
        let admin = matches!(member["status"].as_str(), Some("creator" | "administrator"));
        let url = info["username"]
            .as_str()
            .filter(|v| !v.is_empty())
            .map(|v| format!("https://t.me/{v}"))
            .unwrap_or_default();
        let title = info["title"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(96)
            .collect::<String>();
        Ok(json!({"chat_id":id,"title":title,"url":url,"bot_admin":admin}))
    }
}

async fn verify(c: &mut Context<'_>, r: Request<'_>, bot: &Bot) -> Result<Value> {
    let rows=sqlx::query_as::<_,(String,i64,String,String)>("SELECT kind,id,chat,title FROM (SELECT 'forced' AS kind,id,chat_id::text AS chat,title,sort FROM forced_channels WHERE shop_id=$1 AND is_active UNION ALL SELECT 'trust',id,chat_id::text,title,sort FROM trust_channels WHERE shop_id=$1 AND is_active) x ORDER BY kind,sort,id").bind(c.shop).fetch_all(&mut *c.db).await?;
    let mut redis = r
        .app
        .cache
        .get_multiplexed_async_connection()
        .await
        .map_err(|_| Failure::Unavailable)?;
    let mut results = vec![];
    let mut n = 0;
    for (kind, id, chat, title) in rows {
        let key = format!(
            "mark:{}:{}:{chat}",
            if kind == "forced" { "join" } else { "trust" },
            c.shop
        );
        let detail = match bot.resolve(&chat).await {
            Ok(info) if info["bot_admin"] == true => "ok",
            Ok(_) => "bot_not_admin",
            Err(code) => code,
        };
        if detail == "ok" {
            n += 1;
            redis
                .del::<_, usize>(key)
                .await
                .map_err(|_| Failure::Unavailable)?;
        } else {
            redis
                .set_ex::<_, _, ()>(key, detail, 900)
                .await
                .map_err(|_| Failure::Unavailable)?;
        }
        results.push(json!({"kind":kind,"id":id,"chat_id":chat,"title":title,"ok":detail=="ok","detail":detail}));
    }
    let mut summary = json!({"checked":results.len(),"ok":n,"failed":results.len()-n});
    c.audit(
        "channel.verify",
        "channel",
        None,
        None,
        Some(summary.clone()),
    )
    .await?;
    summary["results"] = Value::Array(results);
    Ok(summary)
}

async fn add(c: &mut Context<'_>, r: Request<'_>, bot: &Bot) -> Result<Value> {
    let b = r.body;
    let raw = b["chat_id"]
        .as_str()
        .filter(|v| (2..=255).contains(&v.chars().count()))
        .ok_or(Failure::Invalid(vec!["chat_id"]))?;
    let sort = b
        .get("sort")
        .map(|v| {
            v.as_i64()
                .and_then(|n| i32::try_from(n).ok())
                .ok_or(Failure::Invalid(vec!["sort"]))
        })
        .transpose()?
        .unwrap_or_default();
    let active = b
        .get("is_active")
        .map(|v| v.as_bool().ok_or(Failure::Invalid(vec!["is_active"])))
        .transpose()?
        .unwrap_or(true);
    let mut kinds = BTreeSet::new();
    if r.op == AddTrust {
        if let Some(raw) = b.get("kinds") {
            for kind in raw.as_array().ok_or(Failure::Invalid(vec!["kinds"]))? {
                kinds.insert(kind.as_str().ok_or(Failure::Invalid(vec!["kinds"]))?);
            }
        }
        if !kinds.iter().any(|k| reports::KINDS.contains(k)) {
            return Err(Failure::HttpError(422, "kinds_required"));
        }
        if kinds.iter().any(|k| !reports::KINDS.contains(k)) {
            return Err(Failure::HttpError(422, "unknown_kind"));
        }
    }
    let info = bot
        .resolve(raw)
        .await
        .map_err(|e| Failure::HttpError(if e == "bot_stopped" { 503 } else { 422 }, e))?;
    if r.op == CheckChannel {
        return Ok(info);
    }
    if info["bot_admin"] != true {
        return Err(Failure::HttpError(422, "bot_not_admin"));
    }
    let chat = info["chat_id"].as_i64().ok_or(Failure::Unavailable)?;
    let title = info["title"].as_str().unwrap_or_default();
    let url = info["url"].as_str().unwrap_or_default();
    let (action, after, row) = if r.op == AddForced {
        let given = b
            .get("url")
            .map(|v| {
                v.as_str()
                    .filter(|s| s.chars().count() <= 255)
                    .ok_or(Failure::Invalid(vec!["url"]))
            })
            .transpose()?
            .unwrap_or_default()
            .trim();
        let link = if (given.starts_with("https://t.me/") || given.starts_with("tg://"))
            && given.chars().count() > 13
        {
            given
        } else {
            url
        };
        if link.is_empty() {
            return Err(Failure::HttpError(422, "link_required"));
        }
        let name = b
            .get("title")
            .map(|v| {
                v.as_str()
                    .filter(|s| s.chars().count() <= 96)
                    .ok_or(Failure::Invalid(vec!["title"]))
            })
            .transpose()?
            .unwrap_or_default()
            .trim();
        let chat = chat.to_string();
        let label = if !name.is_empty() {
            name
        } else if !title.is_empty() {
            title
        } else {
            &chat
        };
        let row=sqlx::query_scalar::<_,Value>("WITH t AS (INSERT INTO forced_channels(shop_id,chat_id,title,url,sort,is_active,created_at) VALUES($1,$2,$3,$4,$5,true,now()) ON CONFLICT DO NOTHING RETURNING id,chat_id,title,url,sort,is_active) SELECT to_jsonb(t) FROM t").bind(c.shop).bind(&chat).bind(label).bind(link).bind(sort).fetch_optional(&mut *c.db).await?;
        (
            "channel.forced_add",
            json!({"chat_id":chat,"title":label,"url":link,"sort":sort}),
            row,
        )
    } else {
        let row=sqlx::query_scalar::<_,Value>("WITH t AS (INSERT INTO trust_channels(shop_id,chat_id,title,url,sort,is_active,kinds,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,now()) ON CONFLICT DO NOTHING RETURNING id,chat_id,title,url,sort,is_active,kinds) SELECT to_jsonb(t) FROM t").bind(c.shop).bind(chat).bind(title).bind(url).bind(sort).bind(active).bind(json!(kinds)).fetch_optional(&mut *c.db).await?;
        (
            "channel.trust_add",
            json!({"chat_id":chat,"kinds":kinds,"is_active":active}),
            row,
        )
    };
    let row = row.ok_or(Failure::Conflict("channel_exists"))?;
    c.audit(action, "channel", row["id"].as_i64(), None, Some(after))
        .await?;
    Ok(row)
}

async fn labels(c: &mut Context<'_>) -> Result<(String, Value)> {
    let (lang,overrides):(String,Value)=sqlx::query_as("SELECT default_locale,coalesce((SELECT jsonb_object_agg(key,value) FROM bot_texts WHERE shop_id=s.id AND locale=s.default_locale),'{}')||coalesce((SELECT jsonb_object_agg(text_key,temporary_value) FROM temporary_bot_texts WHERE shop_id=s.id AND lang=s.default_locale AND expires_at>now()),'{}') FROM shops s WHERE s.id=$1").bind(c.shop).fetch_one(&mut *c.db).await?;
    Ok((lang, overrides))
}
async fn topics(c: &mut Context<'_>, r: Request<'_>, bot: &Bot) -> Result<Value> {
    let (lang, overrides) = labels(c).await?;
    let text = |key: &str| {
        overrides[key]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| lookup(&lang, key))
            .to_string()
    };
    if r.op == TestTopic {
        let (topic, chat, thread): (String, i64, Option<i64>) = sqlx::query_as(
            "SELECT topic,chat_id,thread_id FROM log_channels WHERE id=$1 AND shop_id=$2",
        )
        .bind(r.id)
        .bind(c.shop)
        .fetch_optional(&mut *c.db)
        .await?
        .ok_or(Failure::NotFound)?;
        let template = text("report_topic_test");
        let body = render(&template, |k| match k {
            "topic" => Some(text(&format!("log_topic_{topic}"))),
            "code" => Some(topic.clone()),
            _ => None,
        })
        .unwrap_or(template);
        let mut data = json!({"chat_id":chat,"text":body,"parse_mode":"HTML"});
        if let Some(t) = thread {
            data["message_thread_id"] = json!(t)
        }
        if bot.token.is_none() {
            return Err(Failure::HttpError(422, "bot_unavailable"));
        }
        let message = bot
            .call("sendMessage", data)
            .await
            .and_then(|v| v["message_id"].as_i64())
            .ok_or(Failure::HttpError(422, "topic_test_failed"))?;
        return Ok(json!({"ok":true,"message_id":message,"topic":topic}));
    }
    let chat = r.body["chat_id"]
        .as_i64()
        .ok_or(Failure::Invalid(vec!["chat_id"]))?;
    if bot.token.is_none() {
        return Err(Failure::HttpError(422, "bot_unavailable"));
    }
    if bot
        .call("getChat", json!({"chat_id":chat}))
        .await
        .ok_or(Failure::HttpError(422, "chat_unreachable"))?["is_forum"]
        != true
    {
        return Err(Failure::HttpError(422, "group_not_forum"));
    }
    let mut created = vec![];
    let mut skipped = vec![];
    let mut failed = vec![];
    let icons = [
        "🛒", "💳", "🧾", "👤", "🚨", "⚙️", "⏱", "📊", "💾", "🤝", "🖥", "🎫", "🧪", "🎁", "📌",
    ];
    for (&topic, icon) in reports::TOPICS[1..].iter().zip(icons) {
        if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM log_channels WHERE shop_id=$1 AND topic=$2 AND chat_id=$3 AND thread_id IS NOT NULL)").bind(c.shop).bind(topic).bind(chat).fetch_one(&mut *c.db).await?{skipped.push(topic);continue}
        let title = format!("{icon} {}", text(&format!("log_topic_{topic}")))
            .chars()
            .take(120)
            .collect::<String>();
        let Some(thread) = bot
            .call("createForumTopic", json!({"chat_id":chat,"name":title}))
            .await
            .and_then(|v| v["message_thread_id"].as_i64())
        else {
            failed.push(topic);
            continue;
        };
        sqlx::query("INSERT INTO log_channels(shop_id,topic,chat_id,thread_id,created_at) VALUES($1,$2,$3,$4,now()) ON CONFLICT(shop_id,topic) DO UPDATE SET chat_id=excluded.chat_id,thread_id=excluded.thread_id").bind(c.shop).bind(topic).bind(chat).bind(thread).execute(&mut *c.db).await?;
        created.push(topic);
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    }
    let mut result = json!({"created":created,"skipped":skipped,"failed":failed});
    result["chat_id"] = json!(chat);
    c.audit(
        "channel.logs_auto_setup",
        "channel",
        None,
        None,
        Some(result.clone()),
    )
    .await?;
    result.as_object_mut().unwrap().remove("chat_id");
    Ok(result)
}
async fn preview(c: &mut Context<'_>, r: Request<'_>, bot: &Bot) -> Result<Value> {
    let key = r.text_key.unwrap_or_default();
    if !matches!(r.locale, Some("fa" | "en")) {
        return Err(Failure::NotFound);
    }
    let default = catalog("fa").get(key).ok_or(Failure::NotFound)?;
    let raw = r.body["value"]
        .as_str()
        .filter(|v| (1..=4000).contains(&v.chars().count()))
        .ok_or(Failure::Invalid(vec!["value"]))?;
    messages::validate(key, raw, default)?;
    let (id,name,user):(Option<i64>,String,String)=sqlx::query_as("SELECT telegram_id,coalesce(nullif(display_name,''),username,''),coalesce(username,'') FROM staff WHERE id=$1").bind(c.staff).fetch_one(&mut *c.db).await?;
    let id = id.ok_or(Failure::Conflict("staff_telegram_required"))?;
    let settings=sqlx::query_scalar::<_,Value>("SELECT coalesce(jsonb_object_agg(key,value),'{}') FROM shop_settings WHERE shop_id=$1 AND key IN ('shop_name','support_username')").bind(c.shop).fetch_one(&mut *c.db).await?;
    let body = render(raw, |k| {
        Some(match k {
            "name" | "first_name" => name.clone(),
            "username" => user.clone(),
            "shop" => settings["shop_name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("PauruBot")
                .to_string(),
            "support" => settings["support_username"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("@support")
                .to_string(),
            _ => format!("{{{k}}}"),
        })
    })
    .ok_or(Failure::Invalid(vec!["value"]))?;
    bot.call(
        "sendMessage",
        json!({"chat_id":id,"text":body,"parse_mode":"HTML"}),
    )
    .await
    .ok_or(Failure::HttpError(422, "preview_send_failed"))?;
    Ok(json!({"sent":true}))
}
pub(super) async fn execute(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let bot = Bot {
        client: reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .map_err(|_| Failure::Unavailable)?,
        token: crate::sessions::login::recovery::bot(r.app, c.shop).await?,
    };
    match r.op {
        CheckChannel | AddForced | AddTrust => add(c, r, &bot).await,
        VerifyChannels => verify(c, r, &bot).await,
        SetupTopics | TestTopic => topics(c, r, &bot).await,
        TestBroadcast => broadcast(c, r, &bot).await,
        PreviewText => preview(c, r, &bot).await,
        _ => Err(Failure::NotFound),
    }
}
async fn broadcast(c: &mut Context<'_>, r: Request<'_>, bot: &Bot) -> Result<Value> {
    let (raw, buttons) = campaigns::test_draft(r)?;
    let id = sqlx::query_scalar::<_, Option<i64>>("SELECT telegram_id FROM staff WHERE id=$1")
        .bind(c.staff)
        .fetch_one(&mut *c.db)
        .await?
        .filter(|v| *v != 0)
        .ok_or(Failure::HttpError(422, "no_telegram"))?;
    let escaped = raw
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let mut data = json!({"chat_id":id,"text":escaped,"parse_mode":"HTML"});
    if !buttons.is_empty() {
        let (lang, overrides) = labels(c).await?;
        let styles = sqlx::query_scalar::<_, Value>(
            "SELECT value FROM shop_settings WHERE shop_id=$1 AND key='button_styles'",
        )
        .bind(c.shop)
        .fetch_optional(&mut *c.db)
        .await?
        .unwrap_or_default();
        let mut rows = vec![];
        for button in buttons {
            let mut text = button["text"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_string();
            let mut out = json!({});
            if let Some(action) = button["action"].as_str() {
                if text.is_empty() {
                    let key = if action == "home" {
                        "adm_bc_act_home".to_string()
                    } else {
                        format!("btn_{action}")
                    };
                    text = overrides[&key]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| lookup(&lang, &key))
                        .to_string();
                    if action != "home" {
                        let style = &styles[action];
                        if matches!(
                            style["style"].as_str(),
                            Some("primary" | "success" | "danger")
                        ) {
                            out["style"] = style["style"].clone();
                        }
                        if let Some(icon) = style["emoji_id"].as_str().filter(|s| !s.is_empty()) {
                            out["icon_custom_emoji_id"] = json!(icon)
                        }
                    }
                }
                out["callback_data"] = if action == "home" {
                    json!("n:home:0")
                } else {
                    json!(format!("mn:{action}"))
                };
            } else {
                out["url"] = button["url"].clone();
            }
            out["text"] = json!(text.chars().take(64).collect::<String>());
            rows.push(vec![out]);
        }
        data["reply_markup"] = json!({"inline_keyboard":rows});
    }
    bot.call("sendMessage", data)
        .await
        .ok_or(Failure::HttpError(502, "telegram_unavailable"))?;
    Ok(json!({"sent_to":id}))
}
