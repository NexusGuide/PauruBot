use super::*;
use sha2::{Digest, Sha256};
use std::io::Cursor;
pub const MAX: usize = 4 * 1024 * 1024;
const INVALID: Fail = Fail(415, "ticket_file_type");
const LARGE: Fail = Fail(413, "ticket_file_too_large");
const MISSING: Fail = Fail(404, "ticket_file_not_found");
const UNAVAILABLE: Fail = Fail(503, "ticket_file_unavailable");
static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

pub(super) fn parameters(headers: &HeaderMap, bytes: &[u8]) -> Result<(String, String, String)> {
    let key = headers
        .get("x-ticket-request-key")
        .and_then(|v| v.to_str().ok())
        .filter(|s| {
            (16..=64).contains(&s.len())
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        })
        .ok_or(BAD)?;
    let mime = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let raw = format!("{:x}", Sha256::digest(bytes));
    let fingerprint = format!("{{\"file\": \"{raw}\", \"mime\": {}}}", json!(mime));
    Ok((
        key.to_owned(),
        mime,
        format!("{:x}", Sha256::digest(fingerprint)),
    ))
}
pub(super) struct File {
    pub data: Vec<u8>,
    pub mime: String,
    pub name: String,
}
pub(super) async fn validate(bytes: Bytes, mime: String) -> Result<File> {
    if bytes.is_empty() || bytes.len() > MAX {
        return Err(LARGE);
    }
    let (data, name) = match mime.as_str() {
        "text/plain" => {
            let txt = std::str::from_utf8(&bytes).map_err(|_| INVALID)?;
            let txt = txt.strip_prefix('\u{feff}').unwrap_or(txt);
            let lower = txt.to_ascii_lowercase();
            if bytes.len() > 512 * 1024
                || txt.bytes().any(|b| b < 32 && !b"\r\n\t".contains(&b))
                || ["<html", "<!doctype", "<svg", "<script", "<?xml"]
                    .iter()
                    .any(|s| lower.contains(s))
            {
                return Err(INVALID);
            }
            (txt.as_bytes().to_vec(), "attachment.txt")
        }
        "image/png" | "image/jpeg" => {
            let png = mime == "image/png";
            let permit = SLOTS.try_acquire().map_err(|_| DOWN)?;
            let clean = tokio::task::spawn_blocking(move || {
                let _slot = permit;
                let format = if png {
                    image::ImageFormat::Png
                } else {
                    image::ImageFormat::Jpeg
                };
                let (w, h) = image::ImageReader::with_format(Cursor::new(&bytes), format)
                    .into_dimensions()
                    .map_err(|_| INVALID)?;
                if u64::from(w) * u64::from(h) > 12_000_000 {
                    return Err(INVALID);
                }
                let rgb = image::load_from_memory_with_format(&bytes, format)
                    .map_err(|_| INVALID)?
                    .into_rgb8();
                let mut output = Cursor::new(Vec::new());
                rgb.write_to(&mut output, format).map_err(|_| INVALID)?;
                if output.get_ref().len() > MAX {
                    return Err(LARGE);
                }
                Ok(output.into_inner())
            })
            .await
            .map_err(|_| DOWN)??;
            (
                clean,
                if png {
                    "attachment.png"
                } else {
                    "attachment.jpg"
                },
            )
        }
        _ => return Err(INVALID),
    };
    Ok(File {
        data,
        mime,
        name: name.into(),
    })
}
pub(super) async fn quota(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    customer: i64,
    ticket: i64,
    size: i64,
) -> Result<()> {
    let (count,total,owned):(i64,i64,i64)=sqlx::query_as("SELECT count(m.attachment_size) FILTER(WHERE t.id=$3),coalesce(sum(m.attachment_size) FILTER(WHERE t.id=$3),0)::bigint,coalesce(sum(m.attachment_size),0)::bigint FROM tickets t JOIN ticket_messages m ON m.ticket_id=t.id WHERE t.shop_id=$1 AND t.customer_id=$2 AND NOT m.attachment_expired").bind(shop).bind(customer).bind(ticket).fetch_one(&mut **tx).await?;
    if count >= 16 || total + size > 16 * 1024 * 1024 || owned + size > 32 * 1024 * 1024 {
        return Err(Fail(409, "ticket_file_quota"));
    }
    Ok(())
}

pub(super) enum Access<'a> {
    Customer(&'a Identity, i64),
    Staff(&'a App, i64, Option<i64>),
}

pub(crate) async fn staff(app: &App, scope: Value, ticket: i64, message: i64) -> Response {
    let result = async {
        let shop = scope["shop"].as_i64().ok_or(DOWN)?;
        let owner = match scope.get("owner") {
            Some(Value::Null) => None,
            Some(n) => Some(n.as_i64().ok_or(DOWN)?),
            None => return Err(DOWN),
        };
        let tx = app.db.begin().await?;
        download(tx, Access::Staff(app, shop, owner), ticket, message).await
    }
    .await;
    match result {
        Ok(response) => response,
        Err(Fail(status, key)) => (
            StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            [("cache-control", "no-store")],
            Json(json!({"error":key})),
        )
            .into_response(),
    }
}

pub(super) async fn download(
    mut tx: Transaction<'_, Postgres>,
    access: Access<'_>,
    ticket: i64,
    message: i64,
) -> Result<Response> {
    use sqlx::Row;
    let (shop, customer, missing) = match access {
        Access::Customer(who, id) => (who.shop, Some(id), "ticket_not_found"),
        Access::Staff(_, shop, id) => (shop, id, "not_found"),
    };
    let row=sqlx::query("SELECT m.id,m.attachment_expired,m.attachment_data,m.attachment_mime,m.attachment_name,m.attachment_file_id FROM tickets t LEFT JOIN ticket_messages m ON m.ticket_id=t.id AND m.id=$4 AND ($3::bigint IS NULL OR NOT m.is_internal) WHERE t.id=$1 AND t.shop_id=$2 AND ($3 IS NULL OR t.customer_id=$3)").bind(ticket).bind(shop).bind(customer).bind(message).fetch_optional(&mut *tx).await?.ok_or(Fail(404,missing))?;
    if row.try_get::<Option<i64>, _>("id")?.is_none() {
        return Err(MISSING);
    }
    tx.commit().await?;
    if row.try_get::<bool, _>("attachment_expired")? {
        return Err(Fail(410, "ticket_file_expired"));
    }
    let file = if let Some(data) = row.try_get::<Option<Vec<u8>>, _>("attachment_data")? {
        File {
            data,
            mime: row
                .try_get::<Option<String>, _>("attachment_mime")?
                .unwrap_or_else(|| "application/octet-stream".into()),
            name: row
                .try_get::<Option<String>, _>("attachment_name")?
                .unwrap_or_else(|| "attachment".into()),
        }
    } else {
        let id = row
            .try_get::<Option<String>, _>("attachment_file_id")?
            .filter(|s| !s.is_empty())
            .ok_or(MISSING)?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(15))
            .build()
            .map_err(|_| UNAVAILABLE)?;
        let personal;
        let token = match access {
            Access::Customer(who, _) => who.token.as_str(),
            Access::Staff(app, shop, _) => {
                personal = crate::sessions::login::recovery::bot(app, shop)
                    .await
                    .map_err(|_| UNAVAILABLE)?
                    .ok_or(UNAVAILABLE)?;
                personal.as_str()
            }
        };
        let data = logo::download(&client, token, &id, MAX)
            .await
            .map_err(|_| UNAVAILABLE)?
            .ok_or(LARGE)?;
        let mime = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
            "image/png"
        } else if data.starts_with(b"\xff\xd8\xff") {
            "image/jpeg"
        } else {
            "text/plain"
        };
        validate(data.into(), mime.into()).await?
    };
    let name = if file
        .name
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        file.name.as_str()
    } else {
        "attachment"
    };
    let disp = format!("attachment; filename=\"{name}\"");
    Ok((
        [
            ("content-type", file.mime.as_str()),
            ("cache-control", "no-store, private"),
            ("pragma", "no-cache"),
            ("x-content-type-options", "nosniff"),
            ("content-security-policy", "default-src 'none'; sandbox"),
            ("content-disposition", disp.as_str()),
        ],
        file.data,
    )
        .into_response())
}
