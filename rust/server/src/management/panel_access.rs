use super::*;
use pauru_server::{
    bulk::allowed,
    token_api::{Driver, Panel},
};
use sqlx::Row;

pub(crate) async fn connect(row: &sqlx::postgres::PgRow) -> Option<Panel> {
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
    let api_token = || -> Option<Option<zeroize::Zeroizing<String>>> {
        let options: Value = row.try_get("options").ok()?;
        let Some(enc) = options["api_token_enc"].as_str().filter(|s| !s.is_empty()) else {
            return Some(None);
        };
        let bytes = zeroize::Zeroizing::new(cipher.decrypt(enc).ok()?);
        Some(Some(zeroize::Zeroizing::new(
            std::str::from_utf8(&bytes).ok()?.to_owned(),
        )))
    };
    let driver = match row.try_get::<&str, _>("kind").ok()? {
        "marzban" => Driver::Marzban,
        "rebecca" => Driver::Rebecca(api_token()?),
        "xui" => Driver::Xui(api_token()?),
        "pasarguard" => Driver::Pasarguard {
            legacy: row.try_get::<Value, _>("options").ok()?["legacy_paths"] == true,
        },
        _ => return None,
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

pub(crate) async fn first_groups(
    db: &mut PgConnection,
    shop: i64,
) -> std::result::Result<Option<Vec<Value>>, sqlx::Error> {
    groups_for(db, shop, None).await
}

pub(crate) async fn groups_for(
    db: &mut PgConnection,
    shop: i64,
    id: Option<i64>,
) -> std::result::Result<Option<Vec<Value>>, sqlx::Error> {
    let Some(row)=sqlx::query("SELECT kind,base_url,username,password_enc,options,tls_cert_pem,allow_private_address FROM panels WHERE shop_id=$1 AND ($2::bigint IS NULL OR id=$2) ORDER BY id LIMIT 1").bind(shop).bind(id).fetch_optional(db).await? else{return Ok(None)};

    let Some(panel) = connect(&row).await else {
        return Ok(None);
    };
    Ok(panel.options().await.ok())
}

pub(super) async fn inspect(ctx: &mut Context<'_>, id: i64, op: Op) -> Result<Value> {
    let row=sqlx::query("SELECT kind,base_url,username,password_enc,options,tls_cert_pem,allow_private_address FROM panels WHERE id=$1 AND shop_id=$2").bind(id).bind(ctx.shop).fetch_optional(&mut *ctx.db).await?.ok_or(Failure::NotFound)?;
    let result = tokio::time::timeout(std::time::Duration::from_secs(17), async {
        let panel = connect(&row).await?;
        if op == PanelAdmins {
            panel.admins().await.ok()
        } else {
            Some(json!({"ok":true,"options":panel.options().await.ok()?}))
        }
    })
    .await
    .ok()
    .flatten();
    if op == PanelAdmins {
        return result.ok_or(Failure::HttpError(502, "admins_unsupported"));
    }
    let mut data =
        result.unwrap_or_else(|| json!({"ok":false,"error":"panel_unavailable","options":[]}));
    if op == PlanOptions {
        data["kind"] = json!(row.try_get::<&str, _>("kind")?)
    }
    Ok(data)
}
pub(super) async fn probe(
    db: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    shop: i64,
    id: i64,
    op: Op,
    cache: &redis::Client,
) -> Result<Value> {
    use pauru_server::panel::monitor::{self, Probe};
    let row=sqlx::query("SELECT kind,base_url,username,password_enc,options,tls_cert_pem,allow_private_address,national_mode FROM panels WHERE id=$1 AND shop_id=$2").bind(id).bind(shop).fetch_optional(&mut **db).await?.ok_or(Failure::NotFound)?;
    if !matches!(row.try_get::<&str, _>("kind")?, "pasarguard" | "marzban") {
        return Err(Failure::HttpError(503, "unsupported_panel"));
    }
    let start = std::time::Instant::now();
    if op == PanelTest {
        let result: std::result::Result<Value, Option<u16>> = tokio::time::timeout(std::time::Duration::from_secs(17),async{
            let panel=connect(&row).await.ok_or(None::<u16>)?;
            let info=panel.system().await.map_err(|e|if let pauru_server::token_api::Error::Http(n)=e{Some(n)}else{None})?;
            let options=tokio::time::timeout(std::time::Duration::from_secs(5),panel.options()).await.ok().and_then(std::result::Result::ok);
            Ok(json!({"ok":true,"detail":"ok","users":info["users_total"],"version":info["version"],"options_error":options.is_none().then_some("panel_unavailable"),"options":options.unwrap_or_default()}))
        }).await.unwrap_or(Err(None));
        let error = result.is_err().then_some("panel_unavailable");
        sqlx::query("UPDATE panels SET is_healthy=$3,health_error=$4,health_checked_at=clock_timestamp(),updated_at=clock_timestamp() WHERE id=$1 AND shop_id=$2").bind(id).bind(shop).bind(result.is_ok()).bind(error).execute(&mut **db).await?;
        return Ok(
            result.unwrap_or_else(|status| json!({"ok":false,"error":error,"status":status}))
        );
    }
    let check = if row.try_get::<bool, _>("national_mode")? {
        json!({"ok":false,"latency_ms":null,"error":"national_network_mode"})
    } else {
        let stats = tokio::time::timeout(std::time::Duration::from_secs(17), async {
            connect(&row).await?.stats().await.ok()
        })
        .await
        .ok()
        .flatten();
        let elapsed = start.elapsed().as_millis() as i32;
        let probe = match &stats {
            Some(stats) => Probe::Success {
                stats,
                latency_ms: elapsed,
            },
            None => Probe::Failure("panel_unavailable"),
        };
        monitor::record(db, cache, shop, id, probe)
            .await
            .map_err(|_| Failure::Unavailable)?;
        json!({"ok":stats.is_some(),"latency_ms":stats.is_some().then_some(elapsed),"error":stats.is_none().then_some("panel_unavailable")})
    };
    let mut out: Value = sqlx::query_scalar(concat!(
        "SELECT data FROM (",
        include_str!("panels.sql"),
        ") AS rows(data) WHERE (data->>'id')::bigint=$2"
    ))
    .bind(shop)
    .bind(id)
    .fetch_one(&mut **db)
    .await?;
    if let Some(fields) = out.as_object_mut() {
        fields.remove("load");
    }
    out["check"] = check;
    Ok(out)
}
