//! Match datetime.isoformat() for UTC timestamps emitted by PostgreSQL JSON.
use serde_json::Value;

pub(crate) fn row(record: &mut Value) {
    for key in [
        "at",
        "last_order",
        "expected",
        "target",
        "paid_at",
        "sold_at",
        "suspended_at",
        "last_billed_at",
        "period_start",
        "period_end",
        "completed_at",
        "fulfilled_at",
        "reviewed_at",
        "checked_at",
        "cert_expires_at",
        "decided_at",
        "expires_at",
        "changed_at",
        "created_at",
        "starts_at",
        "ends_at",
        "revoked_at",
        "scheduled_at",
        "updated_at",
        "last_customer_at",
        "last_staff_at",
        "last_login_at",
        "last_used_at",
        "last_seen_at",
        "read_at",
        "seen_at",
        "blocked_bot_at",
        "next_expiry",
        "trial_at",
        "expire_at",
        "synced_at",
        "online_at",
        "client_at",
        "limited_at",
        "keep_until",
        "cleanup_warned_at",
        "run_at",
        "finished_at",
    ] {
        let Some(Value::String(s)) = record.get_mut(key) else {
            continue;
        };
        // The connection forces UTC. PostgreSQL omits trailing fractional
        // zeroes, while Python emits either six digits or no fraction.
        if let Some((_, digits)) = s.strip_suffix("+00:00").and_then(|x| x.rsplit_once('.'))
            && (1..6).contains(&digits.len())
            && digits.bytes().all(|b| b.is_ascii_digit())
        {
            s.insert_str(s.len() - 6, &"000000"[digits.len()..]);
        }
    }
}

pub fn normalize(mut payload: Value) -> Value {
    // Only touch schema columns, never arbitrary customer JSON or audit snapshots.
    for key in ["items", "messages"] {
        if let Some(Value::Array(rows)) = payload.get_mut(key) {
            rows.iter_mut().for_each(row);
        }
    }
    if let Some(ticket) = payload.get_mut("ticket") {
        row(ticket);
    }
    payload
}

#[test]
fn only_formats_projected_datetimes() {
    use serde_json::json;
    let short = "2026-01-01T00:00:00.1234+00:00";
    let full = "2026-01-01T00:00:00.123400+00:00";
    let whole = "2026-01-01T00:00:00+00:00";
    let output = normalize(json!({
        "ticket":{"created_at":short,"updated_at":whole,"last_staff_at":null},
        "items":[{"run_at":short,"before":{"created_at":short}}],
        "messages":[{"created_at":short,"text":short}]
    }));
    assert_eq!(
        output["ticket"],
        json!({"created_at":full,"updated_at":whole,"last_staff_at":null})
    );
    assert_eq!(
        output["items"][0],
        json!({"run_at":full,"before":{"created_at":short}})
    );
    assert_eq!(
        output["messages"][0],
        json!({"created_at":full,"text":short})
    );
}
