use super::*;
use pauru_core::{
    menu,
    settings::{spec, truthy},
};

pub(super) fn setting<'a>(cfg: &'a Value, k: &str) -> &'a Value {
    cfg.get(k)
        .or_else(|| spec(k).map(|s| &s.default))
        .unwrap_or(&Value::Null)
}
pub(super) fn languages(cfg: &Value) -> Vec<&str> {
    setting(cfg, "languages")
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| matches!(*s, "en" | "fa"))
        .collect()
}
fn keyboard(cfg: &Value, t: &impl Fn(&str) -> String, staff: bool, base: &str) -> Value {
    let on = |key: &str| truthy(setting(cfg, key));
    let available = menu::Options {
        own: on("own_bot"),
        trial: on("trial_enabled"),
        used: on("trial_used"),
        hide_used: on("trial_hide_after_use"),
        referral: on("referral_enabled"),
        apps: on("download_apps"),
        wheel: on("wheel_enabled"),
        lottery: on("lottery_enabled"),
        accounts: on("panel_accounts_enabled"),
        https: base.starts_with("https://"),
        miniapp: setting(cfg, "miniapp_enabled") != false,
        languages: languages(cfg).len(),
    }
    .available();
    let mode = menu::mode(
        setting(cfg, "menu_mode").as_str().unwrap_or_default(),
        available.contains(&"miniapp"),
    );
    let inline = mode != "reply";
    let custom = cfg["menu_layout"].as_array().filter(|v| !v.is_empty());
    let mut layout = custom.cloned().unwrap_or_else(|| {
        vec![
            json!(["miniapp"]),
            json!(["buy", "trial"]),
            json!(["wallet", "services"]),
            json!(["referral", "reseller", "accounts"]),
            json!(["tickets", "guide"]),
            json!(["wheel", "lottery"]),
            json!(["apps", "language"]),
        ]
    });
    if custom.is_none() && on("own_bot") {
        layout.rotate_left(1)
    }
    if mode == "miniapp" {
        layout = vec![json!(["miniapp"])];
    }
    let button = |key: &str| {
        let web = inline && key == "miniapp";
        let label = if mode == "miniapp" && web {
            "btn_miniapp_open".to_owned()
        } else {
            format!("btn_{key}")
        };
        let mut b = json!({"text":t(&label)});
        let style = &cfg["button_styles"][key];
        if matches!(
            style["style"].as_str(),
            Some("primary" | "success" | "danger")
        ) {
            b["style"] = style["style"].clone();
        }
        if web {
            b["web_app"] = json!({"url":format!("{}/app/",base.trim_end_matches('/'))});
        } else {
            if let Some(icon) = style["emoji_id"].as_str().filter(|s| !s.is_empty()) {
                b["icon_custom_emoji_id"] = json!(icon)
            }
            if inline {
                b["callback_data"] = if key == "admin" {
                    json!("a:home:show:0:0")
                } else {
                    json!(format!("mn:{key}"))
                }
            }
        }
        b
    };
    let mut rows = vec![];
    for row in layout {
        let buttons = row
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|id| available.contains(id))
            .map(button)
            .collect::<Vec<_>>();
        if !buttons.is_empty() {
            rows.push(buttons)
        }
    }
    if !inline && (on("menu_restart_row") || on("keyboard_restart")) {
        rows.push(vec![json!({"text":"/start"})])
    }
    if staff {
        rows.push(vec![button("admin")]);
    }
    if inline {
        json!({"inline_keyboard":rows})
    } else {
        json!({"keyboard":rows,"resize_keyboard":true,"is_persistent":on("menu_persistent")||on("keyboard_persistent")})
    }
}
fn effect(key: &str) -> Option<&'static str> {
    Some(match key {
        "🔥" => "5104841245755180586",
        "👍" => "5107584321108051014",
        "👎" => "5104858069142078462",
        "❤️" => "5159385139981059251",
        "🎉" => "5046509860389126442",
        "💩" => "5046589136895476101",
        _ => return None,
    })
}
fn media(chat: i64, m: &Value) -> Option<(&'static str, Value)> {
    let key = m["type"].as_str()?;
    if matches!(key, "emoji" | "custom_emoji") {
        let value = m["text"].as_str()?;
        let mut body = json!({"chat_id":chat,"text":value});
        if key == "custom_emoji" {
            body["entities"] = json!([{"type":"custom_emoji","offset":0,"length":value.encode_utf16().count(),"custom_emoji_id":m["id"].as_str()?}]);
        }
        return Some(("sendMessage", body));
    }
    let method = match key {
        "animation" => "sendAnimation",
        "sticker" => "sendSticker",
        "video" => "sendVideo",
        "voice" => "sendVoice",
        "video_note" => "sendVideoNote",
        "audio" => "sendAudio",
        "photo" => "sendPhoto",
        _ => return None,
    };
    let mut data = json!({"chat_id":chat});
    data[key] = json!(m["file_id"].as_str().filter(|s| !s.is_empty())?);
    Some((method, data))
}

pub(super) struct Home<'a> {
    pub app: &'a App,
    pub client: &'a reqwest::Client,
    pub who: &'a Identity,
    pub cfg: &'a Value,
    pub staff: bool,
}
impl Home<'_> {
    pub async fn send(
        &self,
        t: &impl Fn(&str) -> String,
        start: Option<&Value>,
        key: &str,
    ) -> Result<()> {
        let Self {
            app,
            client,
            who,
            cfg,
            staff,
        } = self;
        let token = who.token.as_str();
        let chat = who.user.id;
        let decorations = start.is_some() && setting(cfg, "start_decorations") != false;
        if let Some(m) = start {
            if decorations
                && let Some(emoji) = cfg["start_reaction"].as_str().filter(|s| !s.is_empty())
            {
                telegram(client,token,"setMessageReaction",json!({"chat_id":chat,"message_id":m["message_id"],"reaction":[{"type":"emoji","emoji":emoji}],"is_big":setting(cfg,"start_big_reaction")!=false})).await;
            }
            if setting(cfg, "start_media_enabled") != false
                && let Some((method, data)) = media(chat, &cfg["start_media"])
            {
                telegram(client, token, method, data).await;
            }
        }
        let markup = keyboard(cfg, t, *staff, &env::var("PUBLIC_URL").unwrap_or_default());
        let mut text = t(key);
        let watermark = cfg["partner_watermark"].as_str().unwrap_or_default().trim();
        if !watermark.is_empty() && !text.contains(watermark) {
            text.push_str("\n\n");
            text.push_str(watermark);
        }
        let mut body =
            json!({"chat_id":chat,"text":text,"parse_mode":"HTML","reply_markup":markup});
        if decorations && let Some(id) = effect(cfg["start_effect"].as_str().unwrap_or_default()) {
            body["message_effect_id"] = json!(id)
        }
        let mut sent = telegram(client, token, "sendMessage", body.clone()).await;
        if sent.is_none() && body.get("message_effect_id").is_some() {
            body.as_object_mut().unwrap().remove("message_effect_id");
            sent = telegram(client, token, "sendMessage", body).await;
        }
        let sent = sent.ok_or("menu failed")?;
        if key == "welcome"
            && truthy(setting(cfg, "menu_cleanup"))
            && let Some(id) = sent["message_id"].as_i64()
            && let Ok(mut conn) = app.cache.get_multiplexed_async_connection().await
        {
            let bot = token.split(':').next().unwrap_or_default();
            let old = redis::cmd("SET")
                .arg(format!("mark:home:{bot}:{chat}"))
                .arg(id)
                .arg("GET")
                .arg("EX")
                .arg(172800)
                .query_async::<Option<i64>>(&mut conn)
                .await;
            if let Ok(Some(previous)) = old
                && previous != id
            {
                telegram(
                    client,
                    token,
                    "deleteMessage",
                    json!({"chat_id":chat,"message_id":previous}),
                )
                .await;
            }
        }
        Ok(())
    }
}
#[test]
fn own_mini_and_styles() {
    let t = |k: &str| k.to_owned();
    let cfg = json!({"own_bot":true,"languages":["en","fa"],"menu_mode":"inline","button_styles":{"buy":{"style":"primary","emoji_id":"12345"}}});
    let view = keyboard(&cfg, &t, false, "https://shop.invalid");
    let rows = view["inline_keyboard"].as_array().unwrap();
    assert_eq!(rows[0][0]["icon_custom_emoji_id"], "12345");
    assert!(!view.to_string().contains("mn:language"));
    assert_eq!(
        rows.last().unwrap()[0]["web_app"]["url"],
        "https://shop.invalid/app/"
    );
    assert_eq!(
        media(1, &json!({"type":"custom_emoji","text":"🔥","id":"12345"}))
            .unwrap()
            .1["entities"][0]["length"],
        2
    );
}
