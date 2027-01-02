use super::*;

pub(super) async fn status(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    id: i64,
) -> Result<Value> {
    // Limit only the history, since older approvals and pending submissions still count.
    let (cfg,trust,approved,pending,items):(Value,String,bool,bool,Value)=sqlx::query_as(
        "SELECT
        (SELECT coalesce(jsonb_object_agg(key,value),'{}'::jsonb) FROM shop_settings
         WHERE shop_id=$1 AND key IN ('card_verify_enabled','card_verify_min_amount')),
        c.card_trust,
        EXISTS(SELECT FROM verified_cards WHERE shop_id=$1 AND customer_id=$2 AND status='approved'),
        EXISTS(SELECT FROM verified_cards WHERE shop_id=$1 AND customer_id=$2 AND status='pending'),
        (SELECT coalesce(jsonb_agg(to_jsonb(t) ORDER BY t.id DESC),'[]'::jsonb)
         FROM (SELECT id,masked,status FROM verified_cards WHERE shop_id=$1 AND customer_id=$2
         ORDER BY id DESC LIMIT 20)t)
        FROM customers c WHERE shop_id=$1 AND id=$2"
    ).bind(shop).bind(id).fetch_one(&mut **tx).await?;
    let enabled = cfg["card_verify_enabled"] == true;
    let blocked = trust == "blocked";
    let trusted = trust == "trusted";
    Ok(
        json!({"enabled":enabled,"min_amount":cfg["card_verify_min_amount"].as_i64().unwrap_or_default(),
    "blocked":blocked,"trusted":trusted,"approved":approved,
    "can_submit":enabled && !trusted && !blocked && !approved && !pending,"items":items}),
    )
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Evidence {
    intent_key: String,
    number: String,
    image: String,
}
const INVALID: Fail = Fail(422, "card_photo_invalid");
const LARGE: Fail = Fail(422, "card_photo_too_large");
const REQUEST: Fail = Fail(422, "card_request_invalid");
const MAX: usize = 3 * 1024 * 1024;

fn sanitize(raw: Vec<u8>) -> Result<Vec<u8>> {
    use image::{
        DynamicImage, ImageDecoder, ImageFormat,
        codecs::{
            jpeg::{JpegDecoder, JpegEncoder},
            png::PngDecoder,
        },
    };
    use std::io::Cursor;
    fn decode(decoder: impl ImageDecoder) -> Result<DynamicImage> {
        let (w, h) = decoder.dimensions();
        if w > 4096 || h > 4096 || w * h > 12_000_000 {
            return Err(INVALID);
        }
        DynamicImage::from_decoder(decoder).map_err(|_| INVALID)
    }
    let source = match image::guess_format(&raw) {
        Ok(ImageFormat::Jpeg) => decode(JpegDecoder::new(Cursor::new(raw)).map_err(|_| INVALID)?)?,
        Ok(ImageFormat::Png) => {
            let png = PngDecoder::new(Cursor::new(raw)).map_err(|_| INVALID)?;
            if png.is_apng().map_err(|_| INVALID)? {
                return Err(INVALID);
            }
            decode(png)?
        }
        _ => return Err(INVALID),
    };
    let mut rgb = source.to_rgb8();
    if source.color().has_alpha() {
        use image::GenericImageView;
        for (x, y, p) in rgb.enumerate_pixels_mut() {
            let a = u16::from(source.get_pixel(x, y)[3]);
            for c in &mut p.0 {
                *c = ((u16::from(*c) * a + 255 * (255 - a) + 127) / 255) as u8
            }
        }
    }
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 85)
        .encode_image(&rgb)
        .map_err(|_| INVALID)?;
    if out.len() > MAX {
        return Err(LARGE);
    }
    Ok(out)
}

pub(super) async fn submit(
    tx: &mut Transaction<'_, Postgres>,
    redis: &mut MultiplexedConnection,
    who: &Identity,
    id: i64,
    headers: &HeaderMap,
    body: Bytes,
) -> Result<Value> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use pauru_core::operations::{card_mask, card_valid};
    use pauru_server::queue;
    use sha2::{Digest, Sha256};
    let shop = who.shop;
    if webapp::hit(redis, &format!("rl:webapp-card:{shop}:{}", who.user.id), 60)
        .await
        .map_err(|_| DOWN)?
        > 10
    {
        return Err(Fail(429, "rate_limited"));
    }
    if !headers
        .get("content-type")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.split(';').next())
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("application/json"))
        || headers
            .get("content-encoding")
            .is_some_and(|h| !h.as_bytes().eq_ignore_ascii_case(b"identity"))
    {
        return Err(Fail(415, "card_request_invalid"));
    }
    let Evidence {
        intent_key: key,
        number,
        image,
    } = serde_json::from_slice(&body).map_err(|_| REQUEST)?;
    if !(16..=64).contains(&key.len())
        || !key
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        || number.chars().count() > 32
    {
        return Err(REQUEST);
    }
    let number = Zeroizing::new(pauru_core::display::latin(&number).replace([' ', '-'], ""));
    if number.len() != 16 || !card_valid(&number) {
        return Err(Fail(422, "card_number_invalid"));
    }
    if image.len() > 4 * 1024 * 1024 {
        return Err(LARGE);
    }
    let raw = STANDARD.decode(image).map_err(|_| INVALID)?;
    if raw.is_empty() || raw.len() > MAX {
        return Err(LARGE);
    }
    let fingerprint = format!(
        "{:x}",
        Sha256::digest(format!(
            "{shop}:{id}:{}:{:x}",
            number.as_str(),
            Sha256::digest(&raw)
        ))
    );
    let trust = sqlx::query_scalar::<_, String>(
        "SELECT card_trust FROM customers WHERE shop_id=$1 AND id=$2 AND NOT is_banned FOR UPDATE",
    )
    .bind(shop)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    if matches!(trust.as_deref(), None | Some("blocked")) {
        return Err(Fail(403, "card_verification_blocked"));
    }
    if let Some((old,card))=sqlx::query_as::<_,(Option<String>,Value)>("SELECT request_fingerprint,jsonb_build_object('id',id,'masked',masked,'status',status) FROM verified_cards WHERE shop_id=$1 AND customer_id=$2 AND client_intent_key=$3").bind(shop).bind(id).bind(&key).fetch_optional(&mut **tx).await?{
        if old.as_deref()!=Some(&fingerprint){return Err(Fail(409,"card_verification_conflict"))}
        return Ok(json!({"card":card}))
    }
    let policy = status(tx, shop, id).await?;
    if policy["enabled"] != true || policy["trusted"] == true {
        return Err(Fail(409, "card_verification_unavailable"));
    }
    if policy["approved"] == true {
        return Err(Fail(409, "card_already_verified"));
    }
    if policy["can_submit"] != true {
        return Err(Fail(409, "card_verify_pending"));
    }
    let clean = tokio::task::spawn_blocking(move || sanitize(raw))
        .await
        .map_err(|_| DOWN)??;
    let file = receipts::store(who, &clean)
        .await
        .map_err(|_| Fail(503, "card_photo_unavailable"))?;
    let digest = format!(
        "{:x}",
        Sha256::digest(format!("{shop}:{}", number.as_str()))
    );
    let other=sqlx::query_scalar::<_,i64>("SELECT customer_id::bigint FROM verified_cards WHERE shop_id=$1 AND customer_id<>$2 AND digest=$3 ORDER BY id LIMIT 1").bind(shop).bind(id).bind(&digest).fetch_optional(&mut **tx).await?;
    let masked = card_mask(&number);
    let card:i64=sqlx::query_scalar("INSERT INTO verified_cards(shop_id,customer_id,last4,masked,digest,photo_file_id,status,client_intent_key,request_fingerprint,created_at) VALUES($1,$2,$3,$4,$5,$6,'pending',$7,$8,now()) RETURNING id::bigint").bind(shop).bind(id).bind(&number[12..]).bind(&masked).bind(digest).bind(file).bind(key).bind(fingerprint).fetch_one(&mut **tx).await?;
    queue::enqueue(
        tx,
        queue::Job {
            shop: Some(shop),
            queue: "notify",
            kind: "card_verify",
            payload: &json!({"card_id":card,"other_customer_id":other}),
            dedupe: Some(&format!("card:{card}:review")),
            maximum: 8,
            delay_seconds: 0.,
        },
        None,
    )
    .await?;
    Ok(json!({"card":{"id":card,"masked":masked,"status":"pending"}}))
}
