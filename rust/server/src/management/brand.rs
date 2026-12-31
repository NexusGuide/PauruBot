use super::*;
use axum::{
    extract::{FromRequest, Multipart},
    http::StatusCode,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{DynamicImage, ImageDecoder, ImageFormat, Rgba, RgbaImage, imageops};
use std::io::Cursor;

const MAX: usize = 2 * 1024 * 1024;
static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
pub(super) async fn form(
    headers: &HeaderMap,
    bytes: Bytes,
) -> std::result::Result<Value, StatusCode> {
    let mut name = String::new();
    let mut reset = String::new();
    let mut image = None;
    let bad = StatusCode::UNPROCESSABLE_ENTITY;
    if headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| s.starts_with("multipart/form-data"))
    {
        let mut req = axum::extract::Request::new(axum::body::Body::from(bytes));
        *req.headers_mut() = headers.clone();
        let mut multi = Multipart::from_request(req, &()).await.map_err(|_| bad)?;
        while let Some(field) = multi.next_field().await.map_err(|e| e.status())? {
            match field.name() {
                Some("image") if field.file_name().is_some() => {
                    let data = field.bytes().await.map_err(|e| e.status())?;
                    if data.len() > MAX {
                        return Err(StatusCode::PAYLOAD_TOO_LARGE);
                    }
                    image = Some(STANDARD.encode(data));
                }
                Some("name") => name = field.text().await.map_err(|_| bad)?,
                Some("reset_icon") => reset = field.text().await.map_err(|_| bad)?,
                _ => {}
            }
        }
    } else if bytes.is_empty()
        || headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|s| s.starts_with("application/x-www-form-urlencoded"))
    {
        for (k, v) in form_urlencoded::parse(&bytes) {
            match k.as_ref() {
                "name" => name = v.into_owned(),
                "reset_icon" => reset = v.into_owned(),
                _ => {}
            }
        }
    } else {
        return Err(bad);
    }
    if name.chars().count() > 60 {
        return Err(bad);
    }
    let reset = match reset.to_ascii_lowercase().as_str() {
        "true" | "on" | "yes" | "1" | "t" | "y" => true,
        "false" | "off" | "no" | "0" | "f" | "n" | "" => false,
        _ => return Err(bad),
    };
    Ok(
        json!({"name":name.split_whitespace().collect::<Vec<_>>().join(" "),"reset":reset,"image":image}),
    )
}

fn icons(raw: &[u8]) -> Option<Value> {
    let input = Cursor::new(raw);
    let mut decoder: Box<dyn ImageDecoder + '_> = match image::guess_format(raw).ok()? {
        ImageFormat::Jpeg => Box::new(image::codecs::jpeg::JpegDecoder::new(input).ok()?),
        ImageFormat::Png => {
            let d = image::codecs::png::PngDecoder::new(input).ok()?;
            if d.is_apng().ok()? {
                return None;
            }
            Box::new(d)
        }
        ImageFormat::WebP => {
            let d = image::codecs::webp::WebPDecoder::new(input).ok()?;
            if d.has_animation() {
                return None;
            }
            Box::new(d)
        }
        _ => return None,
    };
    let (w, h) = decoder.dimensions();
    if w.min(h) == 0 || w.max(h) > 8192 || w.max(h) > w.min(h) * 16 || w * h > 12_000_000 {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut source = DynamicImage::from_decoder(decoder).ok()?;
    source.apply_orientation(orientation);
    let source = DynamicImage::ImageRgba8(source.into_rgba8());
    let mut result = json!({});
    for (name, size, side, opaque) in [
        ("icon-192.png", 192, 192, false),
        ("icon-512.png", 512, 512, false),
        ("icon-maskable-512.png", 512, 288, true),
        ("apple-touch-icon.png", 180, 180, true),
        ("favicon.png", 32, 32, false),
    ] {
        let image = source.resize(side, side, imageops::FilterType::Lanczos3);
        let mut canvas = RgbaImage::from_pixel(
            size,
            size,
            if opaque { Rgba([255; 4]) } else { Rgba([0; 4]) },
        );
        imageops::overlay(
            &mut canvas,
            &image,
            i64::from((size - image.width()) / 2),
            i64::from((size - image.height()) / 2),
        );
        let mut out = Cursor::new(Vec::new());
        canvas.write_to(&mut out, ImageFormat::Png).ok()?;
        result[name] = json!(STANDARD.encode(out.into_inner()));
    }
    Some(result)
}

fn summary(data: &Value) -> Value {
    json!({"name":data["name"].as_str().unwrap_or_default(),"revision":data["revision"].as_str().unwrap_or_default(),"custom":data["icons"].as_object().is_some_and(|v|!v.is_empty())})
}
pub(super) async fn execute(c: &mut Context<'_>, req: Request<'_>) -> Result<Value> {
    let key = match req.text_key {
        Some("admin") => "install_admin",
        Some("app") => "install_app",
        _ => return Err(Failure::Invalid(vec!["target"])),
    };
    let root: Option<i64> =
        sqlx::query_scalar("SELECT id FROM shops WHERE parent_id IS NULL ORDER BY id LIMIT 1")
            .fetch_optional(&mut *c.db)
            .await?;
    if root != Some(c.shop) {
        return if req.op == Brand {
            Ok(json!({"available":false}))
        } else {
            Err(Failure::Forbidden)
        };
    }
    let generated = if let Some(encoded) = req.body["image"].as_str() {
        let permit = SLOTS.try_acquire().map_err(|_| Failure::Unavailable)?;
        let raw = STANDARD
            .decode(encoded)
            .map_err(|_| Failure::Rule("install_image_invalid"))?;
        Some(
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                icons(&raw)
            })
            .await
            .map_err(|_| Failure::Unavailable)?
            .ok_or(Failure::Rule("install_image_invalid"))?,
        )
    } else {
        None
    };
    if req.op == SaveBrand {
        sqlx::query("SELECT id FROM shops WHERE id=$1 FOR UPDATE")
            .bind(c.shop)
            .execute(&mut *c.db)
            .await?;
    }
    let prev = sqlx::query_scalar::<_, Value>(
        "SELECT value FROM shop_settings WHERE shop_id=$1 AND key=$2",
    )
    .bind(c.shop)
    .bind(key)
    .fetch_optional(&mut *c.db)
    .await?
    .unwrap_or_default();
    let mut before = summary(&prev);
    if req.op == Brand {
        before["available"] = json!(true);
        return Ok(before);
    }
    let mut salt = [0u8; 8];
    getrandom::getrandom(&mut salt).map_err(|_| Failure::Unavailable)?;
    let icons = generated.unwrap_or_else(|| {
        if req.body["reset"] == true {
            json!({})
        } else {
            prev.get("icons").cloned().unwrap_or(json!({}))
        }
    });
    let data = json!({"name":req.body["name"],"revision":format!("{:016x}",u64::from_be_bytes(salt)),"icons":icons});
    sqlx::query("INSERT INTO shop_settings(shop_id,key,value) VALUES($1,$2,$3) ON CONFLICT(shop_id,key) DO UPDATE SET value=excluded.value").bind(c.shop).bind(key).bind(&data).execute(&mut *c.db).await?;
    let after = summary(&data);
    c.audit(
        "settings.update",
        key,
        None,
        Some(before),
        Some(after.clone()),
    )
    .await?;
    Ok(after)
}
