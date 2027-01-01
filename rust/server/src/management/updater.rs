use super::*;
use redis::AsyncCommands;
use std::sync::LazyLock;

static TAG: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^v?[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.]+)?$").unwrap());

fn available(latest: &str, installed: &str, channel: &str) -> bool {
    if !TAG.is_match(latest) || (channel == "dev" && !latest.contains('-')) {
        return false;
    }
    let installed = if TAG.is_match(installed) {
        installed
    } else {
        crate::VERSION
    };
    if !TAG.is_match(installed) {
        return false;
    }
    type Parts<'a> = Vec<(bool, usize, &'a str)>;
    fn key(tag: &str) -> (Parts<'_>, bool, Parts<'_>) {
        let (core, pre) = tag
            .trim_start_matches('v')
            .split_once('-')
            .unwrap_or((tag.trim_start_matches('v'), ""));
        fn part(p: &str) -> (bool, usize, &str) {
            if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) {
                let n = p.trim_start_matches('0');
                (false, n.len(), n)
            } else {
                (true, 0, p)
            }
        }
        (
            core.split('.').map(part).collect(),
            pre.is_empty(),
            pre.split('.').map(part).collect(),
        )
    }
    key(latest) > key(installed)
}

pub(super) async fn handle_update(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    const REQUEST: &str = "updater:request";
    let mut cache = r
        .app
        .cache
        .get_multiplexed_async_connection()
        .await
        .map_err(|_| Failure::Unavailable)?;
    if r.op == CancelUpdate {
        let canceled = cache
            .del::<_, usize>(REQUEST)
            .await
            .map_err(|_| Failure::Unavailable)?
            != 0;
        if canceled {
            c.audit("system.update_canceled", "system", None, None, None)
                .await?;
        }
        return Ok(json!({"canceled":canceled}));
    }
    let keys = [
        "heartbeat",
        "version",
        "channel",
        "previous",
        "previous_channel",
        "pre_dev_backup",
        "latest",
        "state",
        "last_action",
        "log",
        "request",
    ];
    let vals: Vec<Option<String>> = redis::cmd("MGET")
        .arg(keys.map(|v| format!("updater:{v}")).to_vec())
        .query_async(&mut cache)
        .await
        .map_err(|_| Failure::Unavailable)?;
    let data: std::collections::HashMap<_, _> = keys.into_iter().zip(vals).collect();
    let get = |k: &str| data[k].as_deref().filter(|v| !v.is_empty());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| Failure::Unavailable)?
        .as_secs() as i64;
    let online = get("heartbeat")
        .and_then(|v| v.parse::<i64>().ok())
        .is_some_and(|t| t > now - 60);
    if r.op == UpdateStatus {
        let pending = get("request")
            .and_then(|v| serde_json::from_str::<Value>(v).ok())
            .filter(Value::is_object);
        return Ok(
            json!({"agent_online":online,"app_version":crate::VERSION,"installed":get("version"),"channel":get("channel"),"previous":get("previous"),"previous_channel":get("previous_channel"),"has_pre_dev_backup":get("pre_dev_backup").is_some(),"latest":get("latest"),"state":data["state"],"last_action":data["last_action"],"log":data["log"],"pending":pending,"update_available":available(get("latest").unwrap_or_default(),get("version").unwrap_or_default(),get("channel").unwrap_or_default())}),
        );
    }
    let action = r.body["action"]
        .as_str()
        .filter(|a| matches!(*a, "update" | "rollback"))
        .ok_or(Failure::Invalid(vec!["action"]))?;
    let mut body = json!({"action":action});
    if !r.body["channel"].is_null() {
        let channel = r.body["channel"]
            .as_str()
            .filter(|k| matches!(*k, "stable" | "beta" | "dev"))
            .ok_or(Failure::Invalid(vec!["channel"]))?;
        if action == "update" {
            body["channel"] = json!(channel);
        }
    }
    if !r.body["version"].is_null() {
        let version = r.body["version"]
            .as_str()
            .filter(|v| v.chars().count() <= 40)
            .ok_or(Failure::Invalid(vec!["version"]))?;
        if !version.is_empty() {
            if !TAG.is_match(version) {
                return Err(Failure::Conflict("bad_version"));
            }
            if action == "update" {
                body["version"] = json!(version);
            }
        }
    }
    if !online {
        return Err(Failure::Conflict("agent_offline"));
    }
    if get("state") == Some("running") {
        return Err(Failure::Conflict("update_running"));
    }
    if action == "rollback" && get("previous").is_none() {
        return Err(Failure::Conflict("nothing_to_roll_back"));
    }
    // The host agent reads one line and expects a space after the colon.
    let payload = body.to_string().replace(':', ": ").replace(',', ", ");
    let sent: Option<String> = redis::cmd("SET")
        .arg(REQUEST)
        .arg(payload)
        .arg("NX")
        .arg("EX")
        .arg(300)
        .query_async(&mut cache)
        .await
        .map_err(|_| Failure::Unavailable)?;
    if sent.is_none() {
        return Err(Failure::Conflict("update_pending"));
    }
    c.audit(
        if action == "rollback" {
            "system.rollback_requested"
        } else {
            "system.update_requested"
        },
        "system",
        None,
        None,
        Some(body.clone()),
    )
    .await?;
    Ok(json!({"requested":body}))
}
#[test]
fn version_order() {
    assert!(available("v1.0.0-beta.10", "1.0.0-beta.2", "beta"));
    assert!(!available("v1.0.0", "0.1.0-dev", "dev"));
    assert!(available("1.0.0", "1.0.0-rc", "stable"));
    assert!(!available("1.0.0-rc", "1.0.0", "beta"));
}
