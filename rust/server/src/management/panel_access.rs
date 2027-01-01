use super::*;
use pauru_server::{
    bulk::allowed,
    token_api::{Driver, Panel},
};
use sqlx::Row;

async fn connect(row: &sqlx::postgres::PgRow) -> Option<Panel> {
    let base = reqwest::Url::parse(row.try_get("base_url").ok()?).ok()?;
    if base.scheme() != "https" {
        return None;
    }
    let host = base.host_str()?.trim_matches(['[', ']']);
    let private = row.try_get::<bool, _>("allow_private_address").ok()?;
    let cipher = stock::secret_cipher(b"panel").ok()?;
    let encrypted: &str = row.try_get("password_enc").ok()?;
    let password = zeroize::Zeroizing::new(cipher.decrypt(encrypted).ok()?);
    let addresses = tokio::net::lookup_host((host, base.port_or_known_default()?))
        .await
        .ok()?
        .collect::<Vec<_>>();
    if !addresses.iter().all(|addr| allowed(addr.ip(), private)) {
        return None;
    }
    let driver = Driver::Pasarguard {
        legacy: row.try_get::<Value, _>("options").ok()?["legacy_paths"] == true,
    };
    Panel::with_certificate(
        base,
        *addresses.first()?,
        driver,
        row.try_get("username").ok()?,
        std::str::from_utf8(&password).ok()?.to_owned(),
        row.try_get("tls_cert_pem").ok()?,
    )
    .ok()
}

pub(super) async fn roles(ctx: &mut Context<'_>, id: i64) -> Result<Value> {
    let row=sqlx::query("SELECT kind,base_url,username,password_enc,options,tls_cert_pem,allow_private_address FROM panels WHERE id=$1 AND shop_id=$2")
 .bind(id).bind(ctx.shop).fetch_optional(&mut *ctx.db).await?.ok_or(Failure::NotFound)?;
    if row.try_get::<&str, _>("kind")? != "pasarguard" {
        return Err(Failure::HttpError(422, "account_panel_not_pasarguard"));
    }
    let result = tokio::time::timeout(std::time::Duration::from_secs(17), async {
        connect(&row).await?.admin_roles().await.ok()
    })
    .await;
    Ok(match result {
        Ok(Some(roles)) => json!({"ok":true,"roles":roles}),
        _ => json!({"ok":false,"roles":[],"error":"panel_unavailable"}),
    })
}
