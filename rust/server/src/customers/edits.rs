//! Customer metadata and trial eligibility. No wallet or panel mutations.
use super::{Action, App, Failure, sessions, timestamps};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State, rejection::JsonRejection},
    http::HeaderMap,
    response::Response,
    routing::{patch, post},
};
use serde_json::{Value, json};
use sqlx::PgConnection;
pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/api/admin/customers/{customer_id}", patch(update))
        .route(
            "/api/admin/customers/{customer_id}/trial-again",
            post(trial),
        )
        .layer(DefaultBodyLimit::max(65536))
}
#[derive(Clone, Copy)]
pub struct Edit<'a> {
    id: i64,
    changes: Option<&'a Value>,
    correlation: Option<&'a str>,
}
async fn update(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<i64>,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    let Ok(Json(mut patch)) = body else {
        return sessions::invalid(&h, &[]);
    };
    if let Err(field) = normalize(&mut patch) {
        return sessions::invalid(&h, &[field]);
    }
    let edit = Edit {
        id,
        changes: Some(&patch),
        correlation: sessions::request_id(&h),
    };
    sessions::response(&app, &h, Action::EditCustomer(edit)).await
}
async fn trial(State(app): State<App>, h: HeaderMap, Path(id): Path<i64>) -> Response {
    let edit = Edit {
        id,
        changes: None,
        correlation: sessions::request_id(&h),
    };
    sessions::response(&app, &h, Action::EditCustomer(edit)).await
}
const FIELDS: [&str; 8] = [
    "note",
    "locale",
    "tags",
    "risk",
    "card_trust",
    "color",
    "hidden_panel_ids",
    "is_test",
];
fn normalize(patch: &mut Value) -> Result<(), &'static str> {
    let map = patch.as_object_mut().ok_or("body")?;
    map.retain(|key, _| FIELDS.contains(&key.as_str()));
    for name in FIELDS {
        let Some(v) = map.get_mut(name) else { continue };
        if v.is_null() {
            match name {
                "hidden_panel_ids" => *v = json!([]),
                "risk" => *v = json!("none"),
                "card_trust" => *v = json!("normal"),
                "is_test" => return Err(name),
                _ => (),
            }
            continue;
        }
        let valid = match name {
            "note" | "locale" => v.as_str().is_some_and(|s| {
                !s.contains('\0') && s.chars().count() <= if name == "note" { 2000 } else { 8 }
            }),
            "color" => matches!(
                v.as_str(),
                Some("red" | "orange" | "yellow" | "green" | "blue" | "purple")
            ),
            "risk" => matches!(v.as_str(), Some("none" | "low" | "medium" | "high")),
            "card_trust" => matches!(v.as_str(), Some("normal" | "trusted" | "blocked")),
            "is_test" => v.is_boolean(),
            "tags" => {
                let tags = v.as_array_mut().filter(|a| a.len() <= 20).ok_or(name)?;
                for tag in tags {
                    let text = tag.as_str().filter(|s| !s.contains('\0')).ok_or(name)?;
                    *tag = Value::String(text.chars().take(24).collect())
                }
                true
            }
            "hidden_panel_ids" => {
                let ids = v.as_array().filter(|a| a.len() <= 200).ok_or(name)?;
                let mut ids = ids
                    .iter()
                    .map(|n| n.as_i64().ok_or(name))
                    .collect::<Result<Vec<_>, _>>()?;
                ids.sort_unstable();
                ids.dedup();
                *v = json!(ids);
                true
            }
            _ => false,
        };
        if !valid {
            return Err(name);
        }
    }
    Ok(())
}
impl Edit<'_> {
    pub async fn apply(
        self,
        db: &mut PgConnection,
        shop: i64,
        staff: i64,
    ) -> Result<Value, Failure> {
        let id = self.id;
        let fields = include_str!("../customer_fields.sql");
        let select = format!(
            "SELECT row_to_json(t) FROM (SELECT {fields} FROM customers c WHERE shop_id=$1 AND id=$2 FOR UPDATE) t"
        );
        let prev: Value = sqlx::query_scalar(&select)
            .bind(shop)
            .bind(id)
            .fetch_optional(&mut *db)
            .await?
            .ok_or(Failure::NotFound)?;
        let (action, before, after, reply) = if let Some(changes) = self.changes {
            if let Some(ids) = changes["hidden_panel_ids"].as_array() {
                let owned:i64=sqlx::query_scalar("SELECT count(*) FROM panels WHERE shop_id=$1 AND id IN (SELECT value::bigint FROM jsonb_array_elements_text($2::jsonb))")
 .bind(shop).bind(&changes["hidden_panel_ids"]).fetch_one(&mut *db).await?;
                if owned as usize != ids.len() {
                    return Err(Failure::NotFound);
                }
            }
            let query = include_str!("patch.sql").replace("{fields}", fields);
            let mut customer: Value = sqlx::query_scalar(&query)
                .bind(shop)
                .bind(id)
                .bind(changes)
                .fetch_one(&mut *db)
                .await?;
            timestamps::row(&mut customer);
            let (mut old, mut new) = (json!({}), json!({}));
            for key in FIELDS {
                if prev[key] != customer[key] {
                    old[key] = prev[key].clone();
                    new[key] = customer[key].clone()
                }
            }
            (
                "customer.update",
                Some(old),
                Some(new),
                json!({"customer":customer}),
            )
        } else {
            let result = sqlx::query(include_str!("trial.sql"))
                .bind(shop)
                .bind(id)
                .execute(&mut *db)
                .await?;
            if result.rows_affected() == 0 {
                return Err(Failure::Conflict("trial_not_used"));
            }
            ("customer.trial_again", None, None, json!({"ok":true}))
        };
        sqlx::query("INSERT INTO audit_log(shop_id,actor_type,actor_id,action,entity,entity_id,before,after,ip,created_at,correlation_id)
 VALUES($1,'staff',$2,$3,'customer',$4,$5,$6,'127.0.0.1',now(),$7)")
 .bind(shop).bind(staff).bind(action).bind(id).bind(before).bind(after).bind(self.correlation).execute(db).await?;
        Ok(reply)
    }
}
#[test]
fn normalize_partial_changes() {
    let mut p =
        json!({"tags":["آ".repeat(26)],"risk":null,"hidden_panel_ids":[7,3,7],"balance":400});
    normalize(&mut p).unwrap();
    assert_eq!(
        p,
        json!({"tags":["آ".repeat(24)],"risk":"none","hidden_panel_ids":[3,7]})
    );
    assert!(normalize(&mut json!({"is_test":null})).is_err());
}
