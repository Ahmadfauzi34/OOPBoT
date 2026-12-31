//! Backup policy, info, list, and delete handlers.

use super::{read_backup_manifest_from_tar, staging};
use crate::common::time::{
    epoch_ms, epoch_ms_to_iso, parse_iso_to_epoch_ms_opt as parse_iso_to_epoch_ms,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub(in crate::interfaces::host) const BACKUP_FORMAT: &str = "oopbot-config-backup";
pub(in crate::interfaces::host) const BACKUP_VERSION: u64 = 1;
pub(in crate::interfaces::host) const BACKUP_EXCLUDED: &[&str] =
    &["sessions", "bin", "tmp", "oopbot-debug.log", "crashes.json"];

/// Backup tanpa kunci (tahap 1 kredensial): berkas kredensial tidak
/// pernah masuk arsip, di akar legacy maupun di `system/`. Restore
/// backup lama yang masih membawanya melewati entri ini — kunci
/// tidak pernah mendarat dari backup, harus dimasukkan ulang.
pub(in crate::interfaces::host) const BACKUP_CREDENTIAL_EXCLUDED: &[&str] = &["auth.json", ".env"];

/// Inside `system/`, a backup also never carries the conflict
/// quarantine (old credentials) or the migration lock; the excluded
/// entries above now live there too, so they are excluded at that
/// depth as well as at the legacy root.
pub(in crate::interfaces::host) const BACKUP_SYSTEM_EXCLUDED: &[&str] = &[
    "sessions",
    "bin",
    "tmp",
    "oopbot-debug.log",
    "crashes.json",
    "conflicts",
    ".migration.lock",
    "auth.json",
    ".env",
];

mod names;

pub(in crate::interfaces::host) fn is_credential_file_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    // pubring.gpg is public: explicit exception.
    if lower == "pubring.gpg" {
        return false;
    }
    if is_credential_direct(&lower) || has_credential_stem(&lower) {
        return true;
    }
    // Bounded tail stripping; never unflags.
    let mut stem = lower.as_str();
    for _ in 0..3 {
        let Some(stripped) = strip_known_tail(stem) else {
            return false;
        };
        stem = stripped;
        if is_credential_direct(stem) || has_credential_stem(stem) {
            return true;
        }
    }
    false
}

// Path-aware rule; non-UTF8 names fail closed.
pub(in crate::interfaces::host) fn is_credential_path(
    rel: &Path,
    name: &std::ffi::OsStr,
) -> bool {
    let Some(name) = name.to_str() else {
        return true;
    };
    let normalized = name.trim_end_matches(['.', ' ']);
    if is_credential_file_name(normalized) {
        return true;
    }
    let parts: Vec<String> = rel
        .components()
        .map(|c| {
            c.as_os_str()
                .to_string_lossy()
                .trim_end_matches(['.', ' '])
                .to_ascii_lowercase()
        })
        .collect();
    if parts
        .iter()
        .any(|p| [".ssh", ".aws", ".kube", ".gnupg"].contains(&p.as_str()))
    {
        return true;
    }
    let parent = parts.len().checked_sub(2).map(|i| parts[i].as_str());
    let file = parts.last().map(String::as_str).unwrap_or("");
    matches!(
        (parent, file),
        (Some(".docker"), "config.json")
            | (Some(".aws"), "config")
            | (Some(".kube"), "config")
            | (Some("gh"), "hosts.yml")
            | (Some(".m2"), "settings.xml")
    ) || parts
        .windows(2)
        .any(|w| w[0] == ".config" && w[1] == "gcloud")
}

fn is_credential_direct(lower: &str) -> bool {
    BACKUP_CREDENTIAL_EXCLUDED.contains(&lower)
        || names::CREDENTIAL_FILE_NAMES.contains(&lower)
        || lower.ends_with(".pem")
        || lower.ends_with(".key")
        || [
            ".p12", ".pfx", ".kdbx", ".keystore", ".jks", ".keytab", ".ppk", ".env", ".envrc",
            ".asc", ".gpg", "-key.json", ".tfstate", ".p8", ".pgp", ".ovpn", ".kdb",
            ".pkcs12", ".keychain", ".keychain-db", ".psafe3", ".1pif", ".bks", ".pvk",
            ".snk", ".pri", ".rdp", ".wallet", ".mnemonic", ".agilekeychain", ".opvault",
            ".age",
        ]
        .iter()
        .any(|suffix| lower.ends_with(suffix))
        || lower.starts_with(".env.")
        || lower == ".envrc"
        || lower.starts_with("secret")
        || lower.starts_with("firebase-adminsdk")
        || lower.starts_with("credentials.")
        || lower.starts_with("token.")
        || lower.ends_with(".bak")
        || lower.ends_with(".old")
        || lower.ends_with(".orig")
        || lower.ends_with('~')
        || (lower.starts_with("ssh_host_") && lower.ends_with("_key"))
}

fn strip_known_tail(name: &str) -> Option<&str> {
    [
        ".tar.gz", ".template", ".example", ".swp", ".swo", ".tmp", ".save", ".copy",
        ".tgz", ".zip", ".7z", ".rar", ".tar", ".1",
    ]
    .iter()
    .find_map(|tail| name.strip_suffix(tail))
    .filter(|stem| !stem.is_empty())
}

// Bounded credential stem, config/data extensions only.
fn has_credential_stem(name: &str) -> bool {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, Some(ext)),
        _ => (name, None),
    };
    if let Some(ext) = ext {
        if !["json", "yaml", "yml", "toml", "ini", "txt", "env"].contains(&ext) {
            return false;
        }
    }
    [
        "api-key", "private-key", "service-account", "client-secret", "access-token",
        "apikey", "api_key", "password", "credentials", "token", "auth",
    ]
    .iter()
    .any(|word| bounded_contains(stem, word))
}

fn bounded_contains(stem: &str, word: &str) -> bool {
    stem.match_indices(word).any(|(at, _)| {
        let before_ok = at == 0 || matches!(stem.as_bytes()[at - 1], b'-' | b'_' | b'.');
        let end = at + word.len();
        let after_ok =
            end == stem.len() || matches!(stem.as_bytes()[end], b'-' | b'_' | b'.');
        before_ok && after_ok
    })
}

pub(in crate::interfaces::host) fn backups_dir(config_dir: &Path) -> PathBuf {
    config_dir.parent().unwrap_or(config_dir).join("backups")
}

pub(in crate::interfaces::host) fn validate_backup_path(config_dir: &Path, name: &str) -> Result<PathBuf, Value> {
    let bad = name.is_empty()
        || name.starts_with('.')
        || !name.ends_with(".tar.gz")
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0');
    if bad {
        return Err(json!({
            "type": "oopbot_result",
            "ok": false,
            "code": "bad_name",
            "error": format!("Not a backup name: {}", name),
            "data": {}
        }));
    }
    Ok(backups_dir(config_dir).join(name))
}

/// Batas kredensial kanonik yang ditulis create.rs ke manifest;
/// info hanya meneruskan keadaannya, bukan teks manifest.
/// One shared definition (KAMBUHAN gate: duplicated bound
/// recorded #213, diverged #228): create writes this exact
/// text, info compares against it; never copy it elsewhere.
pub(super) const KNOWN_CREDENTIALS_BOUND: &str =
    "known patterns only; workspace/memori/data copied verbatim except known credential file names, neutral-named secrets not recognized";

/// Tri-state batas (D1): known hanya teks kanonik persis;
/// manifest terbaca tanpa field/kosong/asing = unknown_legacy
/// (teks suntingan tak pernah diteruskan); gagal baca =
/// unreadable, sejalan field error.
fn credentials_bound_state(manifest: Option<&Value>) -> &'static str {
    match manifest {
        None => "unreadable",
        Some(m) if m.get("credentialsBound").and_then(|v| v.as_str())
            == Some(KNOWN_CREDENTIALS_BOUND) => "known",
        Some(_) => "unknown_legacy",
    }
}

pub(in crate::interfaces::host) fn backup_info_json(archive: &Path, name: &str) -> Value {
    let meta = std::fs::metadata(archive).ok();
    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let mtime_ms = meta
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or_else(epoch_ms);
    let fallback_iso = epoch_ms_to_iso(mtime_ms);

    match read_backup_manifest_from_tar(archive) {
        Ok((manifest, _)) => {
            let created_at = manifest
                .get("createdAt")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty() && parse_iso_to_epoch_ms(s).is_some())
                .unwrap_or(&fallback_iso);
            let oopbot_version = manifest
                .get("oopbotVersion")
                .cloned()
                .unwrap_or(Value::Null);
            json!({
                "name": name,
                "size": size,
                "createdAt": created_at,
                "oopbotVersion": oopbot_version,
                "credentialsBoundState": credentials_bound_state(Some(&manifest)),
                "error": Value::Null
            })
        }
        Err((_code, i18n_key, message)) => json!({
            "name": name,
            "size": size,
            "createdAt": fallback_iso,
            "oopbotVersion": Value::Null,
            "credentialsBoundState": credentials_bound_state(None),
            "error": message,
            "errorI18n": { "key": i18n_key }
        }),
    }
}

pub(in crate::interfaces::host) fn handle_list_backups(config_dir: &Path) -> Value {
    let dir = backups_dir(config_dir);
    let mut backups = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || !name.ends_with(".tar.gz") {
                continue;
            }
            let path = entry.path();
            if path.is_file() {
                backups.push(backup_info_json(&path, &name));
            }
        }
    }
    backups.sort_by(|a, b| {
        let ca = a["createdAt"].as_str().unwrap_or("");
        let cb = b["createdAt"].as_str().unwrap_or("");
        let na = a["name"].as_str().unwrap_or("");
        let nb = b["name"].as_str().unwrap_or("");
        cb.cmp(ca).then_with(|| nb.cmp(na))
    });
    json!({
        "type": "oopbot_result",
        "ok": true,
        "data": {
            "dir": dir.to_string_lossy(),
            "backups": backups,
            // Pembaca permukaan retensi staging (formal #62):
            // baris sebab+path entri tertahan untuk UI backup.
            "stagingHold": staging::held_surface_lines(config_dir)
        }
    })
}

pub(in crate::interfaces::host) fn handle_backup_delete(config_dir: &Path, params: &Value) -> Value {
    let name = params["name"].as_str().unwrap_or("");
    let path = match validate_backup_path(config_dir, name) {
        Ok(p) => p,
        Err(err_res) => return err_res,
    };
    if let Err(e) = std::fs::remove_file(&path) {
        if e.kind() != std::io::ErrorKind::NotFound {
            return json!({
                "type": "oopbot_result",
                "ok": false,
                "code": "io_error",
                "error": format!("Failed to delete backup: {}", e),
                "data": {}
            });
        }
    }
    json!({
        "type": "oopbot_result",
        "ok": true,
        "data": {}
    })
}

#[cfg(test)]
mod tests;
