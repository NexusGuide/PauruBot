use super::*;
use axum::{
    Router,
    extract::{DefaultBodyLimit, Path, rejection::JsonRejection},
    routing::{delete, get},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sqlx::{Postgres, Transaction};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/auth/api-keys", get(list).post(create))
        .route("/api/auth/api-keys/{key_id}", delete(revoke))
        .layer(DefaultBodyLimit::max(8192))
}
#[derive(Deserialize)]
pub(crate) struct Input {
    name: String,
    read_only: Option<bool>,
    expires_at: Option<String>,
}
#[derive(Clone, Copy)]
pub(crate) enum Request<'a> {
    List,
    Create(&'a Input),
    Revoke(i64),
}
async fn list(State(app): State<App>, headers: HeaderMap) -> Response {
    response(&app, &headers, Action::Keys(Request::List)).await
}
async fn create(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<Input>, JsonRejection>,
) -> Response {
    let Ok(Json(data)) = body else {
        return invalid(&headers, &["name"]);
    };
    response(&app, &headers, Action::Keys(Request::Create(&data))).await
}
async fn revoke(State(app): State<App>, headers: HeaderMap, Path(id): Path<i64>) -> Response {
    response(&app, &headers, Action::Keys(Request::Revoke(id))).await
}
const VIEW: &str = "SELECT json_build_object('id',id,'name',name,'prefix',prefix,'read_only',read_only,'created_at',created_at,'expires_at',expires_at,'last_used_at',last_used_at,'revoked_at',revoked_at) FROM staff_api_keys WHERE staff_id=$1 AND ($2::bigint IS NULL OR id=$2) ORDER BY id DESC";
pub(super) async fn execute(
    tx: &mut Transaction<'_, Postgres>,
    session: &Session,
    shop: i64,
    request: Request<'_>,
) -> Result<Value, Failure> {
    let staff = session.staff_id;
    let mut secret = None;
    let mut audit = None;
    if !matches!(request, Request::List) {
        // Serialize the per-staff quota, including concurrent creates and revocations.
        sqlx::query("SELECT id FROM staff WHERE id=$1 AND shop_id=$2 AND session_version=$3 AND is_active FOR UPDATE")
 .bind(staff).bind(session.shop_id).bind(session.session_version).fetch_optional(&mut **tx).await?.ok_or(Failure::Revoked)?;
    }
    let id = match request {
        Request::List => None,
        Request::Create(data) => {
            if !(1..=64).contains(&data.name.chars().count()) {
                return Err(Failure::Invalid(vec!["name"]));
            }
            let name = match data.name.trim() {
                "" => "key",
                n => n,
            };
            if let Some(exp) = &data.expires_at {
                let valid=sqlx::query_scalar::<_,bool>(r"SELECT $1::text ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}[Tt ][0-9]{2}:[0-9]{2}(:[0-9]{2}([.][0-9]+)?)?([Zz]|[+-][0-9]{2}:?[0-9]{2})$' AND $1::text::timestamptz>clock_timestamp()").bind(exp).fetch_one(&mut **tx).await.unwrap_or(false);
                if !valid {
                    return Err(Failure::Rule("expires_at_invalid"));
                }
            }
            let count: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM staff_api_keys WHERE staff_id=$1 AND revoked_at IS NULL",
            )
            .bind(staff)
            .fetch_one(&mut **tx)
            .await?;
            if count >= 10 {
                return Err(Failure::Conflict("too_many_keys"));
            }
            let mut bytes = zeroize::Zeroizing::new([0u8; 38]);
            getrandom::getrandom(&mut bytes[..]).map_err(|_| Failure::Unavailable)?;
            let prefix = bytes[..6]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            let token = zeroize::Zeroizing::new(URL_SAFE_NO_PAD.encode(&bytes[6..]));
            let hash = key_hash(&token);
            let read = data.read_only.unwrap_or(true);
            let key_id:i64=sqlx::query_scalar("INSERT INTO staff_api_keys(staff_id,name,prefix,key_hash,read_only,expires_at,created_at) VALUES($1,$2,$3,$4,$5,$6::text::timestamptz,now()) RETURNING id::bigint").bind(staff).bind(name).bind(&prefix).bind(hash).bind(read).bind(&data.expires_at).fetch_one(&mut **tx).await?;
            secret = Some(format!("pbk_{prefix}_{}", token.as_str()));
            audit = Some((
                "auth.api_key_created",
                Some(json!({"name":name,"read_only":read})),
            ));
            Some(key_id)
        }
        Request::Revoke(id) => {
            let changed=sqlx::query("UPDATE staff_api_keys SET revoked_at=now() WHERE staff_id=$1 AND id=$2 AND revoked_at IS NULL").bind(staff).bind(id).execute(&mut **tx).await?;
            if changed.rows_affected() == 1 {
                audit = Some(("auth.api_key_revoked", None))
            }
            Some(id)
        }
    };
    let mut rows: Vec<Value> = sqlx::query_scalar(VIEW)
        .bind(staff)
        .bind(id)
        .fetch_all(&mut **tx)
        .await?;
    for row in &mut rows {
        crate::timestamps::row(row)
    }
    if id.is_none() {
        return Ok(json!({"items":rows}));
    }
    let item = rows.pop().ok_or(Failure::NotFound)?;
    if let Some((action, after)) = audit {
        sqlx::query("INSERT INTO audit_log(shop_id,actor_type,actor_id,action,entity,entity_id,after,ip,created_at) VALUES($1,'staff',$2,$3,'staff_api_key',$4,$5,$6,now())").bind(shop).bind(staff).bind(action).bind(id).bind(after).bind(&session.ip).execute(&mut **tx).await?;
    }
    Ok(match secret {
        Some(key) => json!({"key":key,"item":item}),
        None => json!({"item":item}),
    })
}

pub(super) async fn authenticate(
    app: &App,
    headers: &HeaderMap,
    action: Action<'_>,
) -> Result<Value, Failure> {
    use subtle::ConstantTimeEq;
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let value = values
        .next()
        .and_then(|v| v.to_str().ok())
        .ok_or(Failure::InvalidKey)?;
    let (scheme, credential) = value.split_once(' ').ok_or(Failure::InvalidKey)?;
    if !scheme.eq_ignore_ascii_case("bearer") || values.next().is_some() {
        return Err(Failure::InvalidKey);
    }
    let (prefix, secret) = credential
        .trim()
        .strip_prefix("pbk_")
        .and_then(|v| v.split_once('_'))
        .ok_or(Failure::InvalidKey)?;
    if prefix.len() != 12 || secret.len() != 43 {
        return Err(Failure::InvalidKey);
    }
    let (key,staff_id,shop_id,version,hash,read_only):(i64,i64,i64,i32,String,bool)=sqlx::query_as(
 "SELECT k.id,k.staff_id,s.shop_id,s.session_version,k.key_hash,k.read_only FROM staff_api_keys k
 JOIN staff s ON s.id=k.staff_id WHERE k.prefix=$1 AND s.is_active AND k.revoked_at IS NULL
 AND (k.expires_at IS NULL OR k.expires_at>now())").bind(prefix).fetch_optional(&app.db).await?.ok_or(Failure::InvalidKey)?;
    if !bool::from(hash.as_bytes().ct_eq(key_hash(secret).as_bytes())) {
        return Err(Failure::InvalidKey);
    }
    if matches!(
        action,
        Action::Keys(_) | Action::List | Action::Manage(_) | Action::Logout
    ) {
        return Err(Failure::BrowserRequired);
    }
    if read_only && action.writes() && !matches!(action,Action::ManageShop(r) if r.audited_view()) {
        return Err(Failure::ReadOnlyKey);
    }
    let data = Session {
        staff_id,
        shop_id,
        session_version: version.into(),
        created_at: 0.,
        ip: "127.0.0.1".into(),
        csrf: String::new(),
        acting_shop_id: None,
    };
    super::authorized(app, data, action, Some(key)).await
}
fn key_hash(secret: &str) -> String {
    format!(
        "{:x}",
        Sha256::new()
            .chain_update(b"api-key:")
            .chain_update(secret.as_bytes())
            .finalize()
    )
}
