use super::*;
use pauru_core::{
    messages::{self, GLOBALS, catalog, fields},
    settings::{CATALOG, spec, truthy},
};
use serde_json::Map;
use std::collections::{BTreeMap, BTreeSet};

fn invalid(k: &'static str) -> Failure {
    Failure::Invalid(vec![k])
}
fn text<'a>(
    b: &'a Value,
    k: &'static str,
    default: &'a str,
    min: usize,
    max: usize,
) -> Result<&'a str> {
    let v = b
        .get(k)
        .map_or(Some(default), Value::as_str)
        .ok_or_else(|| invalid(k))?;
    if !(min..=max).contains(&v.chars().count()) || v.contains('\0') {
        return Err(invalid(k));
    }
    Ok(v)
}
fn variables() -> Value {
    let mut all = BTreeMap::<String, Vec<&str>>::new();
    for (key, t) in catalog("fa") {
        for name in fields(t) {
            all.entry(name).or_default().push(key)
        }
    }
    let mut all: Vec<_> = all.into_iter().collect();
    all.sort_by_key(|(_, keys)| std::cmp::Reverse(keys.len()));
    json!({"items":all.into_iter().map(|(name,keys)|json!({"name":name,"count":keys.len(),"keys":&keys[..keys.len().min(8)]})).collect::<Vec<_>>()})
}
async fn labels(c: &mut Context<'_>, looks: bool) -> Result<Value> {
    let rows = sqlx::query_as::<_, (String, String, String)>(
        "SELECT key,locale,value FROM bot_texts WHERE shop_id=$1 AND locale IN ('fa','en')",
    )
    .bind(c.shop)
    .fetch_all(&mut *c.db)
    .await?;
    let mut overrides = HashMap::<String, Map<String, Value>>::new();
    for (k, l, v) in rows {
        overrides.entry(k).or_default().insert(l, json!(v));
    }
    if looks {
        let saved = sqlx::query_scalar::<_, Value>(
            "SELECT value FROM shop_settings WHERE shop_id=$1 AND key='button_looks'",
        )
        .bind(c.shop)
        .fetch_optional(&mut *c.db)
        .await?
        .filter(truthy)
        .unwrap_or_else(|| json!({}));
        let items: Vec<_> = CATALOG
            .labels
            .iter()
            .map(|k| {
                let label = |lang: &str| {
                    let raw = overrides
                        .get(k)
                        .and_then(|o| o.get(lang))
                        .and_then(Value::as_str)
                        .filter(|v| !v.is_empty())
                        .unwrap_or_else(|| messages::lookup(lang, k));
                    messages::render(raw, |_| None).unwrap_or_else(|| raw.into())
                };
                json!({"key":k,"fa":label("fa"),"en":label("en")})
            })
            .collect();
        return Ok(json!({"items":items,"looks":saved}));
    }
    let items:Vec<_>=catalog("fa").iter().map(|(k,t)|json!({"key":k,"variables":fields(t),"defaults":{"fa":t,"en":catalog("en").get(k).map_or("",String::as_str)},"overrides":overrides.remove(k).unwrap_or_default()})).collect();
    Ok(json!({"items":items,"locales":["fa","en"],"globals":GLOBALS}))
}
async fn links(c: &mut Context<'_>, off: &Map<String, Value>) -> Result<Value> {
    let (bot,own)=sqlx::query_as::<_,(Option<String>,bool)>("SELECT bot_username,parent_id IS NOT NULL AND (own_account_id IS NOT NULL OR coalesce(own_mode='partner_panels',false)) FROM shops WHERE id=$1").bind(c.shop).fetch_one(&mut *c.db).await?;
    let mut cfg:Map<String,Value>=sqlx::query_as::<_,(String,Value)>("SELECT key,value FROM shop_settings WHERE shop_id=$1 AND key IN ('menu_layout','trial_enabled','referral_enabled','download_apps','wheel_enabled','lottery_enabled','panel_accounts_enabled')").bind(c.shop).fetch_all(&mut *c.db).await?.into_iter().collect();
    cfg.extend(off.clone());
    let on = |key: &str| {
        cfg.get(key)
            .or_else(|| spec(key).map(|s| &s.default))
            .is_some_and(truthy)
    };
    let available = pauru_core::menu::Options {
        own,
        trial: on("trial_enabled"),
        referral: on("referral_enabled"),
        apps: on("download_apps"),
        wheel: on("wheel_enabled"),
        lottery: on("lottery_enabled"),
        accounts: on("panel_accounts_enabled"),
        ..Default::default()
    }
    .available();
    let layout = cfg
        .get("menu_layout")
        .filter(|v| truthy(v))
        .unwrap_or(&CATALOG.menu);
    let shown: BTreeSet<_> = layout
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let items:Vec<_>=CATALOG.buttons.iter().map(String::as_str).filter(|item|!matches!(*item,"miniapp"|"language")).map(|item|json!({"item":item,"start":format!("go_{item}"),"on":available.contains(&item)&&shown.contains(item)})).collect();
    Ok(json!({"items":items,"bot_username":bot}))
}
pub(super) fn validate(key: &str, raw: &str, default: &str) -> Result<()> {
    let mut errors = vec![];
    if raw.trim().is_empty() {
        return Err(Failure::TextProblems(vec!["text cannot be empty".into()]));
    }
    let allowed = fields(default);
    let mut used = BTreeSet::new();
    if messages::render(raw, |n| {
        used.insert(n.to_string());
        Some(String::new())
    })
    .is_none()
    {
        errors.push("unbalanced braces or unsupported variable format".to_string());
    }
    for n in used {
        if !GLOBALS.contains(&n.as_str()) && !allowed.contains(&n) {
            errors.push(format!("unknown variable {{{n}}}"))
        }
    }
    let mut stack = vec![];
    let mut rest = raw;
    while let Some((_, tail)) = rest.split_once('<') {
        rest = tail;
        let close = tail.starts_with('/');
        if !tail
            .trim_start_matches('/')
            .starts_with(|ch: char| ch.is_ascii_alphabetic())
        {
            continue;
        }
        let Some((tag, next)) = tail.split_once('>') else {
            errors.push("unclosed html tag".into());
            break;
        };
        rest = next;
        let name = tag
            .trim_matches('/')
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if tag.contains('<')
            || !matches!(
                name.as_str(),
                "b" | "strong"
                    | "i"
                    | "em"
                    | "u"
                    | "ins"
                    | "s"
                    | "strike"
                    | "del"
                    | "code"
                    | "pre"
                    | "a"
                    | "tg-spoiler"
                    | "blockquote"
                    | "tg-emoji"
            )
        {
            errors.push(format!("unsupported html tag <{tag}>"))
        } else if close {
            if stack.last() == Some(&name) {
                stack.pop();
            } else {
                errors.push(format!("mismatched closing tag </{name}>"))
            }
        } else if !tag.ends_with('/') {
            stack.push(name)
        }
    }
    for name in stack.into_iter().rev() {
        errors.push(format!("unclosed html tag <{name}>"))
    }
    if key.starts_with("btn_") || key.contains("_btn_") {
        if raw.contains(['\n', '\r']) {
            errors.push("button label must be one line".into())
        }
        if raw.trim().chars().count() > 64 {
            errors.push("button label is too long (max 64)".into())
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(Failure::TextProblems(errors))
    }
}
async fn edit(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let (loc, key) = (r.locale.unwrap_or_default(), r.text_key.unwrap_or_default());
    let default = catalog("fa")
        .get(key)
        .filter(|_| matches!(loc, "fa" | "en"))
        .ok_or(Failure::NotFound)?;
    if r.op == ResetText {
        sqlx::query("DELETE FROM bot_texts WHERE shop_id=$1 AND locale=$2 AND key=$3")
            .bind(c.shop)
            .bind(loc)
            .bind(key)
            .execute(&mut *c.db)
            .await?;
        c.audit(
            "text.reset",
            "text",
            None,
            None,
            Some(json!({"key":key,"locale":loc})),
        )
        .await?;
        return Ok(
            json!({"key":key,"locale":loc,"value":catalog(loc).get(key).map_or("",String::as_str)}),
        );
    }
    let raw = text(r.body, "value", "", 1, 4000)?;
    validate(key, raw, default)?;
    let before = sqlx::query_scalar::<_, String>(
        "SELECT value FROM bot_texts WHERE shop_id=$1 AND locale=$2 AND key=$3 FOR UPDATE",
    )
    .bind(c.shop)
    .bind(loc)
    .bind(key)
    .fetch_optional(&mut *c.db)
    .await?;
    sqlx::query("INSERT INTO bot_texts(shop_id,locale,key,value,created_at) VALUES($1,$2,$3,$4,now()) ON CONFLICT(shop_id,locale,key) DO UPDATE SET value=excluded.value").bind(c.shop).bind(loc).bind(key).bind(raw).execute(&mut *c.db).await?;
    let out = json!({"key":key,"locale":loc,"value":raw});
    c.audit(
        "text.update",
        "text",
        None,
        Some(json!({"key":key,"locale":loc,"value":before})),
        Some(out.clone()),
    )
    .await?;
    Ok(out)
}
pub(super) async fn execute(
    c: &mut Context<'_>,
    r: Request<'_>,
    off: &Map<String, Value>,
) -> Result<Value> {
    let b = r.body;
    match r.op {
        Variables => Ok(variables()),
        Links => links(c, off).await,
        Texts | Looks => labels(c, r.op == Looks).await,
        SaveText | ResetText => edit(c, r).await,
        ResetTexts => {
            let keys: Vec<String> =
                serde_json::from_value(b["keys"].clone()).map_err(|_| invalid("keys"))?;
            if !(1..=3000).contains(&keys.len()) || keys.iter().any(|k| k.contains('\0')) {
                return Err(invalid("keys"));
            }
            let count = sqlx::query("DELETE FROM bot_texts WHERE shop_id=$1 AND key=ANY($2)")
                .bind(c.shop)
                .bind(keys)
                .execute(&mut *c.db)
                .await?
                .rows_affected();
            c.audit(
                "text.reset_many",
                "text",
                None,
                None,
                Some(json!({"count":count})),
            )
            .await?;
            Ok(json!({"reset":count}))
        }
        TempTexts => {
            let mut items=sqlx::query_scalar::<_,Value>("SELECT to_jsonb(t) FROM (SELECT id,lang,text_key,original_value,temporary_value,expires_at FROM temporary_bot_texts WHERE shop_id=$1 AND expires_at>now() ORDER BY id) t").bind(c.shop).fetch_all(&mut *c.db).await?;
            for v in &mut items {
                timestamps::row(v)
            }
            Ok(json!({"items":items}))
        }
        RevertTemp => {
            let id = r.id.ok_or(Failure::NotFound)?;
            sqlx::query("DELETE FROM temporary_bot_texts WHERE shop_id=$1 AND id=$2 RETURNING id")
                .bind(c.shop)
                .bind(id)
                .fetch_optional(&mut *c.db)
                .await?
                .ok_or(Failure::NotFound)?;
            c.audit("temp_text.revert", "temp_text", Some(id), None, None)
                .await?;
            Ok(json!({"reverted":id}))
        }
        SaveTemp => {
            let ttl = b["ttl_minutes"]
                .as_i64()
                .filter(|n| (1..=4320).contains(n))
                .ok_or_else(|| invalid("ttl_minutes"))?;
            let mut row=sqlx::query_scalar::<_,Value>("INSERT INTO temporary_bot_texts(shop_id,lang,text_key,original_value,temporary_value,expires_at,created_by_staff_id,created_at,updated_at) VALUES($1,$2,$3,$4,$5,now()+$6::bigint*interval '1 minute',$7,now(),now()) ON CONFLICT(shop_id,lang,text_key) DO UPDATE SET temporary_value=excluded.temporary_value,expires_at=excluded.expires_at,created_by_staff_id=excluded.created_by_staff_id,updated_at=now() RETURNING jsonb_build_object('id',id,'expires_at',expires_at)").bind(c.shop).bind(text(b,"lang","fa",1,8)?).bind(text(b,"text_key","",1,96)?).bind(text(b,"original_value","",0,65536)?).bind(text(b,"temporary_value","",1,65536)?).bind(ttl).bind(c.staff).fetch_one(&mut *c.db).await?;
            timestamps::row(&mut row);
            c.audit(
                "temp_text.save",
                "temp_text",
                row["id"].as_i64(),
                None,
                None,
            )
            .await?;
            Ok(row)
        }
        PreviewTable => {
            let mut pairs = vec![];
            if let Some(rows) = b.get("rows") {
                for row in rows.as_array().ok_or_else(|| invalid("rows"))? {
                    if !row
                        .as_object()
                        .is_some_and(|o| o.values().all(Value::is_string))
                    {
                        return Err(invalid("rows"));
                    }
                    pairs.push((
                        text(row, "label", "", 0, 65536)?.into(),
                        text(row, "value", "", 0, 65536)?.into(),
                    ))
                }
            }
            let quote = b
                .get("use_blockquote")
                .map_or(Some(true), Value::as_bool)
                .ok_or_else(|| invalid("use_blockquote"))?;
            let (html, plain) = messages::table(
                &pairs,
                text(b, "title", "", 0, 65536)?,
                text(b, "footer", "", 0, 65536)?,
                quote,
            );
            Ok(json!({"html":html,"plain":plain}))
        }
        _ => Err(Failure::Unavailable),
    }
}
