//! Configuration checklist only. Never return credentials or initiate payments.
use super::{
    App,
    sessions::{self, Action, Failure},
};
use axum::{extract::State, http::HeaderMap, response::Response};
use serde_json::{Value, json};
use sqlx::PgConnection;

pub async fn get(State(app): State<App>, headers: HeaderMap) -> Response {
    sessions::response(&app, &headers, Action::Readiness).await
}
pub async fn fetch(db: &mut PgConnection, shop: i64, features: &Value) -> Result<Value, Failure> {
    let state: Value = sqlx::query_scalar(include_str!("readiness.sql"))
        .bind(shop)
        .fetch_one(db)
        .await?;
    let bot = std::env::var("BOT_TOKEN").is_ok_and(|s| !s.trim().is_empty());
    let public = std::env::var("PUBLIC_URL").is_ok_and(|s| !s.is_empty());
    let payment = payment_check(&state, features, public);
    let mut checks = vec![];
    for (key, ok, to) in [
        ("bot", Some(bot), "/settings"),
        ("panels", state["panels"].as_bool(), "/panels"),
        ("plans", state["plans"].as_bool(), "/catalog"),
        ("payments", payment, "/settings"),
        ("support", state["support"].as_bool(), "/settings"),
        ("terms", state["terms"].as_bool(), "/settings"),
    ] {
        checks.push(json!({"key":key,"ok":ok==Some(true),"to":to}));
        if ok.is_none() {
            checks.last_mut().unwrap()["unverified"] = json!(true);
        }
    }
    Ok(json!({"ready":checks.iter().all(|c|c["ok"]==true),"checks":checks}))
}
fn payment_check(state: &Value, features: &Value, public: bool) -> Option<bool> {
    let partner = state["partner"] == true;
    if !partner && state["card"] == true && features["card_payments"] != false {
        return Some(true);
    }
    if state["hold"] == true || (partner && features["online_gateways"] == false) {
        return Some(false);
    }
    let allowed = |name: &str| {
        !partner
            || state["allowed"].as_array().is_some_and(|a| {
                a.iter().any(|k| {
                    k.as_str()
                        .is_some_and(|s| s.trim().eq_ignore_ascii_case(name))
                })
            })
    };
    if state["stars"] == true && allowed("stars") {
        return Some(true);
    }
    if public && state["zibal_sandbox"] == true && allowed("zibal") {
        return Some(true);
    }
    // A configured gateway may require runtime decryption, a live FX rate or a network check.
    // Avoid claiming success or failure based on the presence of a secret alone.
    if state["enabled"].as_array().is_some_and(|a| {
        a.iter()
            .filter_map(Value::as_str)
            .any(|s| s == "crypto" || allowed(s))
    }) {
        return None;
    }
    Some(false)
}
#[test]
fn partner_rules() {
    let mut state = json!({"partner":true,"card":true,"stars":true,"allowed":[]});
    assert_eq!(payment_check(&state, &Value::Null, true), Some(false));
    state["allowed"] = json!(["stars"]);
    assert_eq!(payment_check(&state, &Value::Null, true), Some(true));
    state["hold"] = json!(true);
    assert_eq!(payment_check(&state, &Value::Null, true), Some(false));
    assert_eq!(
        payment_check(&json!({"enabled":["crypto"]}), &Value::Null, true),
        None
    );
}
