#[path = "backup_verify.rs"]
mod verify;
use super::*;
use pauru_core::settings::truthy;
fn schedule(cfg: &Value) -> Value {
    let env = |name, default| {
        std::env::var(name)
            .ok()
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(default)
    };
    json!({"enabled":cfg["backup_auto_enabled"].as_bool().unwrap_or(true),
    "every_hours":cfg["backup_every_hours"].as_i64().unwrap_or(24).clamp(1,168),
    "hour":cfg["backup_hour"].as_i64().unwrap_or_else(||env("BACKUP_HOUR",4)).rem_euclid(24),
    "keep":cfg["backup_keep"].as_i64().unwrap_or_else(||env("BACKUP_KEEP",14)).max(1),
    "telegram":cfg["backup_send_telegram"].as_bool().unwrap_or_else(||std::env::var("BACKUP_TO_TELEGRAM").map_or(true,|s|matches!(s.to_ascii_lowercase().as_str(),"1"|"yes"|"true"|"on")))})
}
fn valid(name: &str) -> bool {
    let Some(s) = name
        .strip_prefix("paurubot-")
        .and_then(|s| s.strip_suffix(".pbak"))
    else {
        return false;
    };
    let mut parts = s.split('-');
    for len in [8, 6] {
        if !parts
            .next()
            .is_some_and(|s| s.len() == len && s.bytes().all(|c| c.is_ascii_digit()))
        {
            return false;
        }
    }
    parts.next().is_none_or(|s| {
        s.len() == 4
            && s.bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    }) && parts.next().is_none()
}
async fn files(c: &mut Context<'_>) -> Result<Vec<Value>> {
    let dir = directory();
    let mut items = vec![];
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(items),
        Err(_) => return Err(Failure::Unavailable),
    };
    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|_| Failure::Unavailable)?
    {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !valid(&name) {
            continue;
        }
        let Ok(meta) = entry.metadata().await else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let seconds = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .ok_or(Failure::Unavailable)?
            .as_secs_f64();
        items.push(json!({"name":name,"size":meta.len(),"mtime":seconds}));
    }
    Ok(sqlx::query_scalar("SELECT (item-'mtime') || jsonb_build_object('created_at',to_timestamp((item->>'mtime')::double precision)) FROM jsonb_array_elements($1) item ORDER BY (item->>'mtime')::double precision DESC").bind(json!(items)).fetch_all(&mut *c.db).await?)
}
async fn store(c: &mut Context<'_>, k: &str, v: &Value) -> Result<()> {
    sqlx::query("INSERT INTO shop_settings(shop_id,key,value) VALUES($1,$2,$3) ON CONFLICT(shop_id,key) DO UPDATE SET value=excluded.value").bind(c.shop).bind(k).bind(v).execute(&mut *c.db).await?;
    Ok(())
}
pub(super) async fn handle(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    let root: i64 =
        sqlx::query_scalar("SELECT id FROM shops WHERE parent_id IS NULL ORDER BY id LIMIT 1")
            .fetch_one(&mut *c.db)
            .await?;
    if c.shop != root {
        return Err(Failure::HttpError(403, "backup_root_only"));
    }
    if r.writes() && !matches!(r.op, BackupDownload | BackupVerify) {
        sqlx::query("SELECT id FROM shops WHERE id=$1 FOR UPDATE")
            .bind(root)
            .fetch_one(&mut *c.db)
            .await?;
    }
    if r.op == BackupStart {
        use pauru_server::queue;
        if std::env::var("BACKUP_PASSPHRASE")
            .unwrap_or_default()
            .is_empty()
        {
            return Err(Failure::Conflict("backup_passphrase_missing"));
        }
        let key:String=sqlx::query_scalar("SELECT 'backup:manual:'||to_char(statement_timestamp() AT TIME ZONE 'UTC','YYYYMMDDHH24MI')").fetch_one(&mut *c.db).await?;
        let job = queue::enqueue(
            c.db,
            queue::Job {
                shop: Some(c.shop),
                queue: "ops",
                kind: "backup",
                payload: &json!({"label":format!("staff:{}",c.staff)}),
                dedupe: Some(&key),
                maximum: 2,
                delay_seconds: 0.,
            },
            c.cid,
        )
        .await?;
        c.audit("backup.requested", "backup", None, None, None)
            .await?;
        return Ok(json!({"queued":job.is_some()}));
    }
    if matches!(r.op, BackupVerify | BackupDownload | BackupDelete) {
        return archive(c, r).await;
    }
    let mut cfg:Value=sqlx::query_scalar("SELECT coalesce(jsonb_object_agg(key,value),'{}') FROM shop_settings WHERE shop_id=$1 AND key LIKE 'backup_%'").bind(root).fetch_one(&mut *c.db).await?;
    let b = r.body;
    if matches!(r.op, SaveBackupTelegram | BackupTelegram) {
        if r.op == SaveBackupTelegram {
            let ids = b.get("chat_ids").cloned().unwrap_or(json!([]));
            if !ids
                .as_array()
                .is_some_and(|a| a.len() <= 10 && a.iter().all(Value::is_i64))
            {
                return Err(Failure::Invalid(vec!["chat_ids"]));
            }
            if !b["bot_token"].is_null() {
                let token = b["bot_token"]
                    .as_str()
                    .filter(|s| s.len() <= 128)
                    .ok_or(Failure::Invalid(vec!["bot_token"]))?
                    .trim();
                if !token.is_empty()
                    && !token.split_once(':').is_some_and(|(id, key)| {
                        (5..=15).contains(&id.len())
                            && id.bytes().all(|b| b.is_ascii_digit())
                            && (30..=64).contains(&key.len())
                            && key
                                .bytes()
                                .all(|v| v.is_ascii_alphanumeric() || v == b'_' || v == b'-')
                    })
                {
                    return Err(Failure::Rule("bot_token_invalid"));
                }
                let value = if token.is_empty() {
                    json!("")
                } else {
                    json!({"enc":stock::secret_cipher(b"payment")?.encrypt(token.as_bytes())})
                };
                store(c, "backup_bot_token", &value).await?;
                cfg["backup_bot_token"] = value;
            }
            store(c, "backup_chat_ids", &ids).await?;
            c.audit(
                "backup.telegram",
                "backup",
                None,
                None,
                Some(json!({"chat_ids":ids})),
            )
            .await?;
            cfg["backup_chat_ids"] = ids;
        }
        return Ok(
            json!({"bot":truthy(&cfg["backup_bot_token"]),"chat_ids":cfg.get("backup_chat_ids").cloned().unwrap_or(json!([]))}),
        );
    }
    let mut out = json!({});
    if r.op == BackupSchedule {
        let before = schedule(&cfg);
        let every = b["every_hours"].as_i64().unwrap_or(0);
        if !(1..=168).contains(&every)
            || !b["hour"].as_i64().is_some_and(|v| (0..24).contains(&v))
            || !b["keep"].as_i64().is_some_and(|v| (1..=365).contains(&v))
            || !b["enabled"].is_boolean()
            || !b["telegram"].is_boolean()
        {
            return Err(Failure::Invalid(vec![]));
        }
        if every > 24 && every % 24 != 0 {
            return Err(Failure::Rule("backup_every_whole_days"));
        }
        for (src, k) in [
            ("enabled", "backup_auto_enabled"),
            ("every_hours", "backup_every_hours"),
            ("hour", "backup_hour"),
            ("keep", "backup_keep"),
            ("telegram", "backup_send_telegram"),
        ] {
            store(c, k, &b[src]).await?;
            cfg[k] = b[src].clone();
        }
        c.audit(
            "backup.schedule",
            "backup",
            None,
            Some(before),
            Some(schedule(&cfg)),
        )
        .await?;
    } else {
        out["items"] = json!(files(c).await?);
    }
    out["schedule"] = schedule(&cfg);
    out["schedule"]["timezone"] =
        json!(std::env::var("TIMEZONE").unwrap_or_else(|_| "Asia/Tehran".into()));
    out["schedule"]["passphrase_set"] =
        json!(std::env::var("BACKUP_PASSPHRASE").is_ok_and(|s| !s.is_empty()));
    Ok(out)
}

async fn archive(c: &mut Context<'_>, r: Request<'_>) -> Result<Value> {
    use std::path::Path;
    let missing = Failure::HttpError(404, "not_found");
    if r.op == BackupVerify {
        static SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
        let slot = SLOT.try_acquire().map_err(|_| Failure::Unavailable)?;
        let name = r.text_key.unwrap_or_default();
        let checked = if valid(name) {
            let path = Path::new(&directory()).join(name);
            tokio::task::spawn_blocking(move || {
                let _guard = slot;
                let mut options = std::fs::OpenOptions::new();
                options.read(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
                }
                let file = options.open(path).ok()?;
                if !file.metadata().ok()?.is_file() {
                    return None;
                }
                verify::check(file).ok()
            })
            .await
            .map_err(|_| Failure::Unavailable)?
        } else {
            None
        };
        c.audit(
            if checked.is_some() {
                "backup.verified"
            } else {
                "backup.verify_failed"
            },
            "backup",
            None,
            None,
            Some(json!({"name":name})),
        )
        .await?;
        return Ok(checked.unwrap_or(Value::Null));
    }
    let name = r.text_key.unwrap_or_default();
    if !valid(name) {
        return Err(if r.op == BackupDelete {
            Failure::Rule("invalid_backup_name")
        } else {
            missing
        });
    }
    let path = Path::new(&directory()).join(name);
    let meta = tokio::fs::symlink_metadata(&path)
        .await
        .map_err(|_| Failure::HttpError(404, "not_found"))?;
    if !meta.is_file() {
        return Err(missing);
    }
    let info = json!({"name":name});
    if r.op == BackupDelete {
        if ["PAURUBOT_PREVIOUS_BACKUP", "PAURUBOT_PRE_DEV_BACKUP"]
            .iter()
            .filter_map(std::env::var_os)
            .any(|s| Path::new(&s).file_name() == Some(name.as_ref()))
        {
            return Err(Failure::Conflict("backup_protected"));
        }
        c.audit("backup.deleted", "backup", None, None, Some(info))
            .await?;
        tokio::fs::remove_file(path)
            .await
            .map_err(|_| Failure::Unavailable)?;
        return Ok(json!({"deleted":name}));
    }
    let mut options = tokio::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let file = options
        .open(path)
        .await
        .map_err(|_| Failure::HttpError(404, "not_found"))?;
    let actual = file.metadata().await.map_err(|_| Failure::Unavailable)?;
    if !actual.is_file() {
        return Err(missing);
    }
    c.audit("backup.downloaded", "backup", None, None, Some(info))
        .await?;
    *r.archive.lock().map_err(|_| Failure::Unavailable)? = Some(file);
    Ok(json!({"size":actual.len()}))
}

// Only stream the descriptor opened by the authorized transaction, after commit.
pub(super) fn download(r: Request<'_>, body: Value) -> Response {
    let Some(file) = r.archive.lock().ok().and_then(|mut slot| slot.take()) else {
        return Response::builder()
            .status(503)
            .body(axum::body::Body::empty())
            .unwrap();
    };
    Response::builder()
        .header("content-type", "application/octet-stream")
        .header("cache-control", "no-store")
        .header("x-content-type-options", "nosniff")
        .header("content-length", body["size"].as_u64().unwrap_or_default())
        .header(
            "content-disposition",
            format!(
                "attachment; filename=\"{}\"",
                r.text_key.unwrap_or_default()
            ),
        )
        .body(axum::body::Body::from_stream(
            tokio_util::io::ReaderStream::new(file),
        ))
        .unwrap()
}
fn directory() -> String {
    std::env::var("BACKUP_DIR").unwrap_or_else(|_| "/var/lib/paurubot/backups".into())
}
