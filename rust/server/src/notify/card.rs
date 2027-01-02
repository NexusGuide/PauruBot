use super::*;
use std::collections::BTreeSet;

pub(super) async fn deliver(
    app: &App,
    client: &reqwest::Client,
    job: &Claim,
    shop: i64,
) -> Result<Delivery> {
    let Some(card) = job.payload["card_id"].as_i64() else {
        return Ok(Delivery::Invalid);
    };
    let other = job.payload["other_customer_id"].as_i64();
    let Some(ctx)=sqlx::query_scalar::<_,Value>("SELECT jsonb_build_object('locale',s.default_locale,'shop',s.title,
        'owners',s.reseller_profile_id IS NULL AND s.own_account_id IS NULL,
        'masked',v.masked,'file',v.photo_file_id,'customer',coalesce('@'||nullif(c.username,''),nullif(c.first_name,''),c.telegram_id::text),
        'telegram_id',c.telegram_id,'other',coalesce('@'||nullif(o.username,''),nullif(o.first_name,''),o.telegram_id::text),'other_id',o.telegram_id,
        'overrides',coalesce((SELECT jsonb_object_agg(key,value) FROM bot_texts WHERE shop_id=s.id AND locale=s.default_locale),'{}')
        ||coalesce((SELECT jsonb_object_agg(text_key,temporary_value) FROM temporary_bot_texts WHERE shop_id=s.id AND lang=s.default_locale AND expires_at>now()),'{}'))
        FROM verified_cards v JOIN shops s ON s.id=v.shop_id JOIN customers c ON c.shop_id=s.id AND c.id=v.customer_id
        LEFT JOIN customers o ON o.shop_id=s.id AND o.id=$3
        WHERE v.id=$1 AND s.id=$2 AND v.status='pending' AND NOT EXISTS(SELECT FROM shop_settings WHERE shop_id=s.id AND key='alerts_muted' AND value::jsonb ? 'dm:card_verify')").bind(card).bind(shop).bind(other).fetch_optional(&app.db).await? else{return Ok(Delivery::Done)};
    let t = Texts(&ctx);
    let mut caption = t.text(
        "adm_card_verify",
        &[
            (
                "customer",
                esc(ctx["customer"].as_str().unwrap_or_default()),
            ),
            ("telegram_id", ctx["telegram_id"].to_string()),
            ("card", esc(ctx["masked"].as_str().unwrap_or_default())),
        ],
    );
    if let Some(name) = ctx["other"].as_str() {
        caption.push_str("\n\n");
        caption.push_str(&t.text(
            "adm_card_verify_other",
            &[
                ("other", esc(name)),
                ("telegram_id", ctx["other_id"].to_string()),
            ],
        ));
    }
    let buttons = json!({"inline_keyboard":[[{"text":t.text("btn_approve",&[]),"callback_data":format!("a:cardv:ok:{card}:0")},{"text":t.text("btn_reject",&[]),"callback_data":format!("a:cardv:no:{card}:0")}]]});
    let mut chats = BTreeSet::new();
    for (chat,role) in sqlx::query_as::<_,(i64,String)>("SELECT telegram_id::bigint,role::text FROM staff WHERE shop_id=$1 AND is_active AND telegram_id<>0").bind(shop).fetch_all(&app.db).await?{
        if role!="reseller" && pauru_core::access::allows(&role,"payments.review",None){chats.insert(chat);}
    }
    if ctx["owners"] == true {
        chats.extend(
            std::env::var("OWNER_TELEGRAM_IDS")
                .unwrap_or_default()
                .split([',', ';'])
                .filter_map(|s| s.trim().parse::<i64>().ok()),
        );
    }
    for chat in chats {
        let mut body = json!({"chat_id":chat,"parse_mode":"HTML","reply_markup":buttons});
        if let Some(file) = ctx["file"].as_str().filter(|s| !s.is_empty()) {
            body["photo"] = json!(file);
            body["caption"] = json!(caption.chars().take(1024).collect::<String>());
        } else {
            body["text"] = json!(caption)
        }
        match send(app, client, shop, &Value::Null, body).await? {
            Delivery::Done | Delivery::Blocked(_) => (),
            result => return Ok(result),
        }
    }
    Ok(Delivery::Done)
}
