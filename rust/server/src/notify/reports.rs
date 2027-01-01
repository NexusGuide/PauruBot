use super::*;
use std::collections::BTreeSet;

fn field(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Null => "None".into(),
        _ => v.to_string(),
    }
}
fn render(ctx: &Value, kind: &str, p: &Value) -> Option<(String, String)> {
    let t = Texts(ctx);
    let string = |key: &str, default: &str| {
        esc(p[key].as_str().filter(|v| !v.is_empty()).unwrap_or(default))
    };
    let number = |key: &str| p[key].as_i64().unwrap_or_default().to_string();
    let event = p["event"].as_str().unwrap_or_default();
    let text = match kind {
        "report" => {
            let key = p["key"].as_str()?;
            let args = p["params"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| (k.as_str(), esc(&field(v))))
                .collect::<Vec<_>>();
            return Some((p["topic"].as_str()?.to_owned(), t.text(key, &args)));
        }
        "panel_alert"
            if matches!(
                event,
                "down" | "up" | "node_down" | "node_up" | "quota" | "capacity"
            ) =>
        {
            t.text(
                &format!("panel_alert_{event}"),
                &[
                    ("panel", esc(ctx["panel"].as_str()?)),
                    ("node", string("node", "")),
                    ("error", string("error", "-")),
                    ("minutes", number("minutes")),
                    ("percent", number("percent")),
                ],
            )
        }
        "domain_alert" if matches!(event, "down" | "up" | "cert_expiring") => t.text(
            &format!("domain_alert_{event}"),
            &[
                ("host", string("host", "")),
                ("error", string("error", "-")),
                ("days", number("days")),
            ],
        ),
        _ => return None,
    };
    Some(("panels".to_owned(), text))
}
pub(super) async fn deliver(
    app: &App,
    client: &reqwest::Client,
    job: &Claim,
    shop: i64,
) -> Result<Delivery> {
    let p = &job.payload;
    let panel = p["panel_id"].as_i64();
    if job.kind == "panel_alert" && panel.is_none() {
        return Ok(Delivery::Invalid);
    }
    let Some(ctx)=sqlx::query_scalar::<_,Value>("SELECT jsonb_build_object('locale',s.default_locale,'shop',s.title,
 'panel',(SELECT name FROM panels WHERE id=$2 AND shop_id=s.id),
 'owners',s.reseller_profile_id IS NULL AND s.own_account_id IS NULL,
 'muted',(SELECT value FROM shop_settings WHERE shop_id=s.id AND key='alerts_muted'),
 'overrides',coalesce((SELECT jsonb_object_agg(key,value) FROM bot_texts WHERE shop_id=s.id AND locale=s.default_locale),'{}')
 ||coalesce((SELECT jsonb_object_agg(text_key,temporary_value) FROM temporary_bot_texts WHERE shop_id=s.id AND lang=s.default_locale AND expires_at>now()),'{}'))
 FROM shops s WHERE s.id=$1").bind(shop).bind(panel).fetch_optional(&app.db).await? else{return Ok(Delivery::Done)};
    if job.kind == "panel_alert" && ctx["panel"].is_null() {
        return Ok(Delivery::Done);
    }
    let Some((topic, text)) = render(&ctx, &job.kind, p) else {
        return Ok(Delivery::Invalid);
    };
    let muted = |k: &str| {
        ctx["muted"]
            .as_array()
            .is_some_and(|items| items.iter().any(|v| v == k))
    };
    if job.kind != "report" && !muted("dm:panel") {
        let mut chats=sqlx::query_scalar::<_,i64>("SELECT telegram_id::bigint FROM staff WHERE shop_id=$1 AND is_active AND role IN ('owner','admin') AND telegram_id<>0").bind(shop).fetch_all(&app.db).await?.into_iter().collect::<BTreeSet<_>>();
        if ctx["owners"] == true {
            chats.extend(
                std::env::var("OWNER_TELEGRAM_IDS")
                    .unwrap_or_default()
                    .split([',', ';'])
                    .filter_map(|s| s.trim().parse::<i64>().ok()),
            );
        }
        for chat in chats {
            let body = json!({"chat_id":chat,"text":text,"parse_mode":"HTML"});
            match send(app, client, shop, &Value::Null, body).await? {
                Delivery::Blocked(_) | Delivery::Done => {}
                other => return Ok(other),
            }
        }
    }
    if !muted(&format!("group:{topic}")) {
        let fallback = match topic.as_str() {
            "trials" => "orders",
            "referrals" => "payments",
            "crons" => "services",
            _ => "all",
        };
        if let Some((chat,thread))=sqlx::query_as::<_,(i64,Option<i64>)>("SELECT chat_id::bigint,thread_id::bigint FROM log_channels WHERE shop_id=$1 AND topic IN ($2,$3,'all') ORDER BY CASE topic WHEN $2 THEN 0 WHEN $3 THEN 1 ELSE 2 END LIMIT 1").bind(shop).bind(topic).bind(fallback).fetch_optional(&app.db).await?{
 let mut body=json!({"chat_id":chat,"text":text,"parse_mode":"HTML"});
 if let Some(id)=thread{body["message_thread_id"]=json!(id)}
 // A failed log copy must not replay the direct messages.
 let _=send(app,client,shop,&Value::Null,body).await;
 }
    }
    Ok(Delivery::Done)
}

#[test]
fn report_templates() {
    let ctx = json!({"panel":"A&B","overrides":{"panel_alert_down":"{panel}/{error}","domain_alert_cert_expiring":"{host}/{days}","custom":"{name}/{id}"}});
    assert_eq!(
        render(
            &ctx,
            "panel_alert",
            &json!({"event":"down","error":"<bad>"})
        )
        .unwrap()
        .1,
        "A&amp;B/&lt;bad&gt;"
    );
    assert_eq!(
        render(
            &ctx,
            "domain_alert",
            &json!({"event":"cert_expiring","host":"test","days":5})
        )
        .unwrap()
        .1,
        "test/5"
    );
    assert_eq!(
        render(
            &ctx,
            "report",
            &json!({"key":"custom","topic":"trials","params":{"name":"<>","id":13}})
        )
        .unwrap()
        .1,
        "&lt;&gt;/13"
    );
    assert!(render(&ctx, "panel_alert", &json!({"event":"unknown"})).is_none());
}
