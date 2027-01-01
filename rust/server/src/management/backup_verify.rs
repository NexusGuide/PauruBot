//! Read PBAK v1 from an already authorized file descriptor. No database connection
//! is passed to pg_restore and no tar paths are extracted to the filesystem.
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, Write};
use zeroize::Zeroizing;
const BAD: io::ErrorKind = io::ErrorKind::InvalidData;
fn decrypt(input: File, output: &mut File) -> io::Result<()> {
    let mut source = BufReader::new(input);
    let mut header = [0; 31];
    source.read_exact(&mut header)?;
    if &header[..5] != b"PBAK\x01" || !(10..=20).contains(&header[5]) || header[6..8] != [8, 1] {
        return Err(BAD.into());
    }
    let password = Zeroizing::new(std::env::var("BACKUP_PASSPHRASE").map_err(|_| BAD)?);
    if password.is_empty() {
        return Err(BAD.into());
    }
    let params = scrypt::Params::new(header[5], 8, 1, 32).map_err(|_| BAD)?;
    let mut key = Zeroizing::new([0u8; 32]);
    scrypt::scrypt(password.as_bytes(), &header[8..24], &params, key.as_mut()).map_err(|_| BAD)?;
    let cipher = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key.as_ref()).map_err(|_| BAD)?);
    let mut nonce = [0u8; 12];
    nonce[..7].copy_from_slice(&header[24..]);
    let mut buf = Zeroizing::new(vec![0u8; (1 << 20) + 16]);
    for index in 0..=u32::MAX {
        let mut bytes = [0; 4];
        source.read_exact(&mut bytes)?;
        let size = u32::from_be_bytes(bytes) as usize;
        let chunk = buf.get_mut(..size).ok_or(BAD)?;
        source.read_exact(chunk)?;
        let last = source.fill_buf()?.is_empty();
        nonce[7..11].copy_from_slice(&index.to_be_bytes());
        nonce[11] = u8::from(last);
        let plain = cipher
            .open_in_place(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(header),
                chunk,
            )
            .map_err(|_| BAD)?;
        output.write_all(plain)?;
        if last {
            return Ok(());
        }
    }
    Err(BAD.into())
}

pub(super) fn check(input: File) -> io::Result<Value> {
    let mut raw = tempfile::tempfile_in(super::directory())?;
    decrypt(input, &mut raw)?;
    raw.rewind()?;
    let mut dump = tempfile::tempfile_in(super::directory())?;
    let mut manifest = Value::Null;
    let mut master = false;
    let mut seen = std::collections::BTreeMap::new();
    let mut archive = tar::Archive::new(raw);
    for entry in archive.entries()? {
        let mut item = entry?;
        let name = String::from_utf8(item.path_bytes().into_owned()).map_err(|_| BAD)?;
        if !item.header().entry_type().is_file() || seen.contains_key(&name) {
            return Err(BAD.into());
        }
        let mut hash = Sha256::new();
        let size = item.size();
        match name.as_str() {
            "db.dump" => {
                let mut buf = vec![0; 65536];
                loop {
                    let n = item.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    hash.update(&buf[..n]);
                    dump.write_all(&buf[..n])?;
                }
            }
            "manifest.json" | "keys.json" if size <= 1024 * 1024 => {
                let mut data = Zeroizing::new(Vec::new());
                item.read_to_end(&mut data)?;
                hash.update(&*data);
                let value: Value = serde_json::from_slice(&data)?;
                if name == "manifest.json" {
                    manifest = value
                } else {
                    master = value["master_key"].as_str().is_some_and(|s| !s.is_empty());
                }
            }
            _ => return Err(BAD.into()),
        }
        seen.insert(
            name,
            json!({"size":size,"sha256":format!("{:x}",hash.finalize())}),
        );
    }
    drop(archive);
    let files = manifest["files"].as_object().ok_or(BAD)?;
    if seen.len() != 3
        || manifest["format"] != 1
        || !files.contains_key("db.dump")
        || files.iter().any(|(name, v)| seen.get(name) != Some(v))
    {
        return Err(BAD.into());
    }
    dump.rewind()?;
    let mut proc = std::process::Command::new("pg_restore")
        .arg("--list")
        .stdin(dump)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    let mut count = 0u64;
    let mut lines = BufReader::new(proc.stdout.take().ok_or(BAD)?);
    let mut line = Vec::new();
    let result = loop {
        line.clear();
        match lines.read_until(b'\n', &mut line) {
            Ok(0) => break Ok(()),
            Ok(_) => {
                if !matches!(line.first(), Some(b';' | b'\n')) {
                    count += 1
                }
            }
            Err(e) => break Err(e),
        }
    };
    drop(lines);
    if !proc.wait()?.success() {
        return Err(BAD.into());
    }
    result?;
    Ok(json!({"ok":true,"objects":count,"master_key_included":master}))
}
