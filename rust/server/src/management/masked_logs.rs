use super::*;
use axum::response::IntoResponse;
use regex::Regex;
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    sync::LazyLock,
};

static FILTERS: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    [
        (r"\b\d{8,12}:[A-Za-z0-9_-]{30,}", "[REDACTED_BOT_TOKEN]"),
        (
            r#"(?i)(authorization["']?\s*[:=]\s*["']?bearer\s+)[^\s"']+"#,
            "${1}[REDACTED]",
        ),
        (
            r#"(?i)((?:api[_-]?key|secret|token|password|pin)["']?\s*[:=]\s*["']?)[^\s"',;]+"#,
            "${1}[REDACTED]",
        ),
        (r"\b(?:\d[ -]?){15}\d\b", "[REDACTED_CARD]"),
    ]
    .into_iter()
    .map(|(p, s)| (Regex::new(p).unwrap(), s))
    .collect()
});

fn mask(line: &str) -> String {
    FILTERS.iter().fold(line.to_owned(), |s, (re, to)| {
        re.replace_all(&s, *to).into_owned()
    })
}
fn valid(name: &str) -> bool {
    name.chars().count() <= 120
        && !name.contains("..")
        && !name.contains(['/', '\\', '"'])
        && !name.chars().any(char::is_control)
        && Path::new(name)
            .extension()
            .and_then(|v| v.to_str())
            .is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "log" | "txt" | "jsonl"))
}
fn list(dir: &Path) -> Result<Value> {
    let entries = match std::fs::read_dir(dir) {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(json!({"files":[]})),
        Err(_) => return Err(Failure::Unavailable),
    };
    let mut files = vec![];
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !valid(&name) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let mtime = meta
            .modified()
            .ok()
            .and_then(|v| v.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |t| t.as_secs());
        files.push(json!({"name":name,"size":meta.len(),"mtime":mtime}));
    }
    files.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(json!({"files":files}))
}
fn lines(dir: &Path, name: &str, tail: usize, errors: bool, q: &str) -> Result<Value> {
    let missing = || Failure::HttpError(404, "log_not_found");
    if !valid(name) {
        return Err(missing());
    }
    let path = dir.join(name);
    if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
        return Err(missing());
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|_| missing())?;
    let meta = file.metadata().map_err(|_| missing())?;
    if !meta.is_file() {
        return Err(missing());
    }
    let mut reader = BufReader::new(file.take(meta.len()));
    let mut out: VecDeque<String> = VecDeque::new();
    let mut total = 0;
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let size = reader
            .by_ref()
            .take(1_048_577)
            .read_until(b'\n', &mut buf)
            .map_err(|_| Failure::Unavailable)?;
        if size == 0 {
            break;
        }
        if size > 1_048_576 {
            return Err(Failure::HttpError(413, "log_line_too_long"));
        }
        let line = mask(String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']));
        let low = line.to_lowercase();
        if errors
            && !["error", "critical", "exception", "traceback", "fatal"]
                .iter()
                .any(|k| low.contains(k))
        {
            continue;
        }
        if !low.contains(q) {
            continue;
        }
        total += line.len();
        out.push_back(line);
        while out.len() > tail || total > 16 * 1024 * 1024 {
            total -= out.pop_front().unwrap().len();
        }
    }
    Ok(json!({"filename":name,"lines":out}))
}
pub(super) async fn read(r: Request<'_>) -> Result<Value> {
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let permit = SLOTS.try_acquire().map_err(|_| Failure::Unavailable)?;
    let dir = PathBuf::from(
        std::env::var_os("PAURUBOT_LOG_DIR").unwrap_or_else(|| "/var/log/paurubot".into()),
    );
    let listing = r.op == LogFiles;
    let name = r.query.get("filename").cloned().unwrap_or_default();
    if !listing && !(1..=120).contains(&name.chars().count()) {
        return Err(Failure::Invalid(vec!["filename"]));
    }
    let (tail, errors, q) = if r.op == LogRead {
        let tail = r.number("tail", 200)?;
        if !(1..=2000).contains(&tail) {
            return Err(Failure::Invalid(vec!["tail"]));
        }
        let errors = match r
            .query
            .get("errors_only")
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("true" | "1" | "yes" | "on" | "y" | "t") => true,
            None | Some("false" | "0" | "no" | "off" | "n" | "f") => false,
            _ => return Err(Failure::Invalid(vec!["errors_only"])),
        };
        (
            tail as usize,
            errors,
            r.query
                .get("q")
                .map_or(String::new(), |s| s.trim().to_lowercase()),
        )
    } else {
        (2000, false, String::new())
    };
    tokio::task::spawn_blocking(move || {
        let _slot = permit;
        if listing {
            list(&dir)
        } else {
            lines(&dir, &name, tail, errors, &q)
        }
    })
    .await
    .map_err(|_| Failure::Unavailable)?
}
pub(super) fn download(v: Value) -> Response {
    let name = v["filename"].as_str().unwrap_or_default();
    let text = v["lines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    (
        [
            (
                "content-disposition",
                format!("attachment; filename=\"masked-{name}\""),
            ),
            ("cache-control", "no-store".into()),
            ("x-content-type-options", "nosniff".into()),
        ],
        text,
    )
        .into_response()
}
