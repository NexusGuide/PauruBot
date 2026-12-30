use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

const NOT_FOUND: Fail = Fail(404, "not_found");

pub(super) async fn list(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    q: &HashMap<String, String>,
) -> Result<Value> {
    let offset = q
        .get("offset")
        .map(|v| v.parse::<i64>())
        .transpose()
        .map_err(|_| BAD)?
        .unwrap_or(0);
    if offset < 0 {
        return Err(BAD);
    }
    let mut rows:Vec<Value>=sqlx::query_scalar("SELECT json_build_object('id',id,'name',coalesce(nullif(name,''),nullif(note,''),'#'||id),'parts',part_count,'sold_at',sold_at)
 FROM stock_items WHERE shop_id=$1 AND customer_id=$2 AND status='sold' ORDER BY id DESC LIMIT 26 OFFSET $3")
 .bind(shop).bind(id).bind(offset).fetch_all(&mut **tx).await?;
    let next = (rows.len() > 25).then(|| offset + 25);
    rows.truncate(25);
    Ok(crate::timestamps::normalize(
        json!({"items":rows,"next_offset":next}),
    ))
}
fn filename(name: &str) -> String {
    let mut encoded = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            encoded.push(b as char)
        } else {
            use std::fmt::Write;
            let _ = write!(encoded, "%{b:02X}");
        }
    }
    encoded
}
pub(super) async fn deliver(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
    item: i64,
    part: Option<i64>,
) -> Result<Response> {
    let token:String=sqlx::query_scalar("SELECT payload_enc FROM stock_items WHERE shop_id=$1 AND customer_id=$2 AND id=$3 AND status='sold' FOR SHARE").bind(shop).bind(id).bind(item).fetch_optional(&mut **tx).await?.ok_or(NOT_FOUND)?;
    let parts =
        tokio::task::spawn_blocking(move || crate::management::stock::customer_parts(&token))
            .await
            .map_err(|_| DOWN)?
            .ok_or(DOWN)?;
    if let Some(index) = part {
        let p = parts
            .get(usize::try_from(index).map_err(|_| NOT_FOUND)?)
            .ok_or(NOT_FOUND)?;
        let content = match &p.data {
            Some(data) => STANDARD.decode(data).map_err(|_| DOWN)?,
            None => p.text.as_bytes().to_vec(),
        };
        let name = p
            .filename
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(filename)
            .unwrap_or_else(|| format!("config-{item}.txt"));
        return Ok((
            [
                ("content-type", "application/octet-stream".to_owned()),
                ("x-content-type-options", "nosniff".to_owned()),
                (
                    "content-disposition",
                    format!("attachment; filename*=UTF-8''{name}"),
                ),
            ],
            content,
        )
            .into_response());
    }
    let public=parts.into_iter().map(|p|json!({"text":p.text,"filename":p.filename,"as_file":p.as_file,"subscription_url":p.subscription_url,"file":p.data.is_some()})).collect::<Vec<_>>();
    Ok(Json(json!({"id":item,"parts":public})).into_response())
}
