use super::{write_json_file, TMP_SEQ};
use crate::common::time::{
    civil_from_days, epoch_ms, epoch_ms_to_iso, iso_now,
    parse_iso_to_epoch_ms_opt as parse_iso_to_epoch_ms,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub(super) const BACKUP_FORMAT: &str = "oopbot-config-backup";
pub(super) const BACKUP_VERSION: u64 = 1;
pub(super) const BACKUP_EXCLUDED: &[&str] =
    &["sessions", "bin", "tmp", "oopbot-debug.log", "crashes.json"];

/// Backup tanpa kunci (tahap 1 kredensial): berkas kredensial tidak
/// pernah masuk arsip, di akar legacy maupun di `system/`. Restore
/// backup lama yang masih membawanya melewati entri ini — kunci
/// tidak pernah mendarat dari backup, harus dimasukkan ulang.
pub(super) const BACKUP_CREDENTIAL_EXCLUDED: &[&str] = &["auth.json", ".env"];

/// Inside `system/`, a backup also never carries the conflict
/// quarantine (old credentials) or the migration lock; the excluded
/// entries above now live there too, so they are excluded at that
/// depth as well as at the legacy root.
pub(super) const BACKUP_SYSTEM_EXCLUDED: &[&str] = &[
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

fn is_credential_file_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    BACKUP_CREDENTIAL_EXCLUDED.contains(&lower.as_str())
        || matches!(
            lower.as_str(),
            "credentials.json"
                | "credentials"
                | "token.json"
                | "token"
                | "oauth.json"
                | "oauth_creds.json"
                | "id_ed25519"
                | "id_rsa"
        )
        || lower.ends_with(".pem")
        || lower.ends_with(".key")
        // Varian lazim: .env.local/.env.production/.envrc,
        // secret*.json, credentials.*/token.* bentuk apa pun,
        // salinan editor/backup config (.bak/.old/.orig/~ bukan
        // .json, tak ter-strip).
        || lower.starts_with(".env.")
        || lower == ".envrc"
        || lower.starts_with("secret")
        || lower.starts_with("credentials.")
        || lower.starts_with("token.")
        || lower.ends_with(".bak")
        || lower.ends_with(".old")
        || lower.ends_with(".orig")
        || lower.ends_with('~')
}

pub(super) fn backups_dir(config_dir: &Path) -> PathBuf {
    config_dir.parent().unwrap_or(config_dir).join("backups")
}

pub(super) fn validate_backup_path(config_dir: &Path, name: &str) -> Result<PathBuf, Value> {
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

pub(super) fn compact_iso_stamp() -> String {
    let ms = epoch_ms();
    let secs = ms / 1000;
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let hours = rem / 3600;
    let minutes = (rem % 3600) / 60;
    let seconds = rem % 60;
    let (year, month, day) = civil_from_days(days as i64);
    format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
        year, month, day, hours, minutes, seconds
    )
}

fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

/// Sapu staging backup/restore sisa crash yang sudah tua.
/// Staging berisi salinan config plaintext; tanpa sapuan ia
/// tinggal tanpa batas sesudah kill/power-loss. Ambang umur
/// menjaga staging proses lain yang sedang berjalan.
fn staging_owner_pid(name: &str, base: &str) -> Option<u32> {
    // .staging-<pid>-<seq>, .<arsip>.partial-<pid>,
    // <base>.restore-<ms>-<pid>-<seq>, <base>.old-<ms>-<pid>-<seq>
    let tail = if let Some(t) = name.strip_prefix(".staging-") {
        t.split('-').next()?
    } else if let Some(idx) = name.rfind(".partial-") {
        &name[idx + ".partial-".len()..]
    } else if let Some(t) = name
        .strip_prefix(&format!("{}.restore-", base))
        .or_else(|| name.strip_prefix(&format!("{}.old-", base)))
    {
        t.split('-').nth(1)?
    } else {
        return None;
    };
    tail.parse().ok()
}

fn process_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        Path::new(&format!("/proc/{}", pid)).exists()
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}

pub(super) fn sweep_stale_backup_staging(config_dir: &Path) {
    sweep_stale_backup_staging_older_than(config_dir, std::time::Duration::from_secs(3600));
}

pub(super) fn sweep_stale_backup_staging_older_than(
    config_dir: &Path,
    max_age: std::time::Duration,
) {
    let parent = config_dir.parent().unwrap_or(config_dir);
    let base = config_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("agent");
    let mut removed = 0usize;
    for dir in [backups_dir(config_dir), parent.to_path_buf()] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let is_staging = name.starts_with(".staging-")
                || (name.starts_with('.') && name.contains(".partial-"))
                || name.starts_with(&format!("{}.restore-", base))
                || name.starts_with(&format!("{}.old-", base));
            if !is_staging {
                continue;
            }
            // Pid pemilik staging tertanam di nama: proses mati
            // disapu seketika (plaintext tidak menunggu 1 jam),
            // proses hidup dipertahankan berapa pun umurnya.
            // Nama tak terparse pid jatuh ke ambang umur.
            let owner = staging_owner_pid(&name, base);
            let stale = match owner {
                Some(pid) if pid == std::process::id() => false,
                Some(pid) => !process_alive(pid),
                None => entry
                    .path()
                    .symlink_metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age >= max_age),
            };
            if stale && remove_any(&entry.path()).is_ok() {
                removed += 1;
            }
        }
    }
    if removed > 0 {
        crate::common::guard_receipt::record(format!(
            "guard: staging backup basi disapu jumlah={}",
            removed
        ));
    }
}

#[derive(Default)]
struct CopyState {
    count: usize,
    skipped_links: Vec<String>,
    skipped_credentials: Vec<String>,
}

fn copy_config_tree(
    src_dir: &Path,
    dst_dir: &Path,
    rel_dir: &Path,
    depth: usize,
    state: &mut CopyState,
    progress_cb: &mut dyn FnMut(&str, &str, usize),
) -> Result<(), String> {
    std::fs::create_dir_all(dst_dir).map_err(|e| e.to_string())?;
    set_mode(dst_dir, 0o700)?;
    let entries = std::fs::read_dir(src_dir).map_err(|e| e.to_string())?;
    let mut items: Vec<_> = entries.flatten().collect();
    items.sort_by_key(|e| e.file_name());
    for entry in items {
        let name = entry.file_name().to_string_lossy().to_string();
        if depth == 0
            && (BACKUP_EXCLUDED.contains(&name.as_str())
                || BACKUP_CREDENTIAL_EXCLUDED.contains(&name.as_str()))
        {
            continue;
        }
        if depth == 1
            && src_dir.file_name().is_some_and(|n| n == "system")
            && BACKUP_SYSTEM_EXCLUDED.contains(&name.as_str())
        {
            continue;
        }
        // Kredensial dan karantina dikecualikan di kedalaman
        // berapa pun: conflicts/ akar maupun bersarang berisi
        // config korup yang mungkin memuat kunci plaintext.
        let child_rel = rel_dir.join(&name);
        if is_credential_file_name(&name) || name == "conflicts" {
            state.skipped_credentials.push(child_rel.to_string_lossy().to_string());
            continue;
        }
        let src_path = entry.path();
        let dst_path = dst_dir.join(&name);
        let Ok(meta) = std::fs::symlink_metadata(&src_path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            // Symlink tidak pernah disalin: targetnya bisa berkas
            // kredensial di luar pohon config.
            state.skipped_links.push(child_rel.to_string_lossy().to_string());
        } else if meta.is_dir() {
            state.count += 1;
            if state.count == 1 || state.count.is_multiple_of(25) {
                let verb_noun = if state.count == 1 { "item" } else { "items" };
                progress_cb(
                    &format!("Backed up {} {}", state.count, verb_noun),
                    "backup_progress_backed_up",
                    state.count,
                );
            }
            copy_config_tree(
                &src_path,
                &dst_path,
                &child_rel,
                depth + 1,
                state,
                progress_cb,
            )?;
        } else if meta.is_file() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() > 1 {
                    // Hardlink bisa menunjuk berkas kredensial di
                    // luar pohon; isinya tidak disalin.
                    state.skipped_links.push(child_rel.to_string_lossy().to_string());
                    continue;
                }
            }
            std::fs::copy(&src_path, &dst_path).map_err(|e| e.to_string())?;
            set_mode(&dst_path, 0o600)?;
            state.count += 1;
            if state.count == 1 || state.count.is_multiple_of(25) {
                let verb_noun = if state.count == 1 { "item" } else { "items" };
                progress_cb(
                    &format!("Backed up {} {}", state.count, verb_noun),
                    "backup_progress_backed_up",
                    state.count,
                );
            }
        }
    }
    Ok(())
}

pub(super) fn read_backup_manifest_from_tar(
    archive: &Path,
) -> Result<(Value, Vec<String>), (&'static str, &'static str, String)> {
    let list_out = std::process::Command::new("tar")
        .arg("-tzf")
        .arg(archive)
        .output()
        .map_err(|e| {
            (
                "bad_backup",
                "backup_unreadable",
                format!("tar failed: {}", e),
            )
        })?;
    if !list_out.status.success() {
        return Err((
            "bad_backup",
            "backup_damaged",
            format!(
                "The backup is damaged: {}",
                String::from_utf8_lossy(&list_out.stderr).trim()
            ),
        ));
    }
    let raw_list = String::from_utf8_lossy(&list_out.stdout);
    let entries: Vec<String> = raw_list
        .lines()
        .map(|l| l.trim().trim_start_matches("./").to_string())
        .filter(|l| !l.is_empty())
        .collect();
    if entries.is_empty() {
        return Err((
            "not_backup",
            "archive_empty",
            "The archive is empty".to_string(),
        ));
    }
    let first_raw = raw_list.lines().next().unwrap_or("").trim();
    if entries[0] != "manifest.json" {
        return Err((
            "not_backup",
            "backup_not_oopbot",
            "This file is not an OOPBoT configuration backup".to_string(),
        ));
    }

    let manifest_out = std::process::Command::new("tar")
        .arg("-xOzf")
        .arg(archive)
        .arg(first_raw)
        .output()
        .map_err(|e| {
            (
                "bad_backup",
                "backup_unreadable",
                format!("tar read failed: {}", e),
            )
        })?;
    if !manifest_out.status.success() {
        return Err((
            "not_backup",
            "backup_not_oopbot",
            "This file is not an OOPBoT configuration backup".to_string(),
        ));
    }
    let parsed: Value = serde_json::from_slice(&manifest_out.stdout).map_err(|_| {
        (
            "not_backup",
            "backup_not_oopbot",
            "This file is not an OOPBoT configuration backup".to_string(),
        )
    })?;
    if parsed.get("format").and_then(|v| v.as_str()) != Some(BACKUP_FORMAT) {
        return Err((
            "not_backup",
            "backup_not_oopbot",
            "This file is not an OOPBoT configuration backup".to_string(),
        ));
    }
    if parsed.get("version").and_then(|v| v.as_u64()) != Some(BACKUP_VERSION) {
        return Err((
            "backup_version",
            "backup_from_newer_oopbot",
            "This backup is from a newer OOPBoT; update OOPBoT to restore it".to_string(),
        ));
    }
    Ok((parsed, entries))
}

pub(super) fn validate_backup_entries(
    entries: &[String],
) -> Result<(), (&'static str, &'static str, String)> {
    let mut seen_paths = std::collections::HashSet::new();
    for raw_entry in entries.iter().skip(1) {
        let trimmed = raw_entry.trim_end_matches('/');
        if trimmed.is_empty() || trimmed == "config" {
            continue;
        }
        if !trimmed.starts_with("config/") {
            return Err((
                "bad_backup",
                "backup_path_outside_config",
                format!(
                    "The backup holds a file outside the configuration: {}",
                    trimmed
                ),
            ));
        }
        let rel = &trimmed["config/".len()..];
        let segs: Vec<&str> = rel.split('/').collect();
        if segs
            .iter()
            .any(|s| s.is_empty() || *s == "." || *s == ".." || s.contains('\0'))
        {
            return Err((
                "bad_backup",
                "backup_path_unsafe",
                format!("The backup holds an unsafe path: {}", trimmed),
            ));
        }
        if let Some(first) = segs.first() {
            if BACKUP_EXCLUDED.contains(first) {
                return Err((
                    "bad_backup",
                    "backup_holds_excluded",
                    format!("The backup holds {}, which a restore never replaces", first),
                ));
            }
            if *first == "system" {
                if let Some(second) = segs.get(1) {
                    // Credential entries in an old backup are allowed
                    // through validation and skipped at restore time
                    // (never landed), not rejected wholesale.
                    if BACKUP_SYSTEM_EXCLUDED.contains(second)
                        && !BACKUP_CREDENTIAL_EXCLUDED.contains(second)
                        && *second != "conflicts"
                    {
                        return Err((
                            "bad_backup",
                            "backup_holds_excluded",
                            format!(
                                "The backup holds system/{}, which a restore never replaces",
                                second
                            ),
                        ));
                    }
                }
            }
        }
        if !seen_paths.insert(rel.to_string()) {
            return Err((
                "bad_backup",
                "backup_path_twice",
                format!("The backup holds {} twice", rel),
            ));
        }
    }
    Ok(())
}

pub(super) fn backup_info_json(archive: &Path, name: &str) -> Value {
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
                "error": Value::Null
            })
        }
        Err((_code, i18n_key, message)) => json!({
            "name": name,
            "size": size,
            "createdAt": fallback_iso,
            "oopbotVersion": Value::Null,
            "error": message,
            "errorI18n": { "key": i18n_key }
        }),
    }
}

pub(super) fn handle_list_backups(config_dir: &Path) -> Value {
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
            "backups": backups
        }
    })
}

pub(super) fn handle_backup_create(
    config_dir: &Path,
    progress_cb: &mut dyn FnMut(&str, &str, usize),
) -> Value {
    // Normalize legacy root entries into system/ first, so the backup
    // holds one authoritative copy of each machine entry.
    crate::common::system_dir::migrate_machine_entries_best_effort(config_dir);
    sweep_stale_backup_staging(config_dir);
    if let Err(e) = crate::config::store::cleanup_legacy_credential_copies(config_dir) {
        return json!({
            "type": "oopbot_result",
            "ok": false,
            "code": "io_error",
            "error": format!("Failed to migrate legacy credentials before backup: {}", e),
            "data": {}
        });
    }
    let dir = backups_dir(config_dir);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return json!({
            "type": "oopbot_result",
            "ok": false,
            "code": "io_error",
            "error": format!("Failed to create backups directory: {}", e),
            "data": {}
        });
    }

    let stamp = compact_iso_stamp();
    let mut candidate_name = format!("oopbot-config-{}.tar.gz", stamp);
    let mut counter = 2u32;
    while dir.join(&candidate_name).exists() {
        candidate_name = format!("oopbot-config-{}-{}.tar.gz", stamp, counter);
        counter += 1;
    }

    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let staging = dir.join(format!(".staging-{}-{}", std::process::id(), seq));
    let partial = dir.join(format!(
        ".{}.partial-{}",
        candidate_name,
        std::process::id()
    ));
    let final_path = dir.join(&candidate_name);

    let cleanup = |staging: &Path, partial: &Path| {
        let _ = std::fs::remove_dir_all(staging);
        let _ = std::fs::remove_file(partial);
    };

    if let Err(e) = std::fs::create_dir_all(staging.join("config"))
        .and_then(|_| set_mode(&staging, 0o700).map_err(std::io::Error::other))
        .and_then(|_| set_mode(&staging.join("config"), 0o700).map_err(std::io::Error::other))
    {
        cleanup(&staging, &partial);
        return json!({
            "type": "oopbot_result",
            "ok": false,
            "code": "io_error",
            "error": format!("Failed to stage backup: {}", e),
            "data": {}
        });
    }

    let created_at = iso_now();
    let manifest = json!({
        "format": BACKUP_FORMAT,
        "version": BACKUP_VERSION,
        "createdAt": created_at,
        "oopbotVersion": env!("CARGO_PKG_VERSION"),
        // Bukan klaim absolut (formal #60): yang dikecualikan
        // berkas kredensial dikenal + field pola-nama di JSON
        // config mesin; rahasia bernama netral di berkas
        // pengguna (workspace/memori/data) di luar bukti ini.
        "credentialsExcluded": "known-credential-files-and-fields",
    });
    if let Err(e) = write_json_file(&staging.join("manifest.json"), &manifest) {
        cleanup(&staging, &partial);
        return json!({
            "type": "oopbot_result",
            "ok": false,
            "code": "io_error",
            "error": format!("Failed to write backup manifest: {}", e),
            "data": {}
        });
    }

    let mut copy_state = CopyState::default();
    if let Err(e) = copy_config_tree(
        config_dir,
        &staging.join("config"),
        Path::new(""),
        0,
        &mut copy_state,
        progress_cb,
    ) {
        cleanup(&staging, &partial);
        return json!({
            "type": "oopbot_result",
            "ok": false,
            "code": "io_error",
            "error": format!("Failed to copy configuration: {}", e),
            "data": {}
        });
    }

    // Semua JSON config staged (root + system/**, termasuk
    // engines/custom) dibersihkan field kredensialnya sebelum
    // diarsipkan. Staged korup dikecualikan dan disebut di hasil.
    // Kegagalan strip/hapus = backup berhenti jujur, bukan
    // mengarsipkan berkas yang mungkin berkunci.
    let (corrupt_config_excluded, non_json_config_excluded) =
        match strip_staged_tree(&staging.join("config")) {
        Ok(v) => v,
        Err(e) => {
            cleanup(&staging, &partial);
            return json!({
                "type": "oopbot_result",
                "ok": false,
                "code": "io_error",
                "error": format!("Failed to strip credentials from staged backup: {}", e),
                "data": {}
            });
        }
    };

    let tar_out = std::process::Command::new("tar")
        .arg("-czf")
        .arg(&partial)
        .arg("-C")
        .arg(&staging)
        .arg("manifest.json")
        .arg("config")
        .output();

    if let Err(e) = std::fs::remove_dir_all(&staging) {
        let _ = std::fs::remove_file(&partial);
        return json!({
            "type": "oopbot_result",
            "ok": false,
            "code": "io_error",
            "error": format!("Failed to remove backup staging {}: {}", staging.display(), e),
            "data": {}
        });
    }
    match tar_out {
        Ok(o) if o.status.success() => {}
        Ok(o) => {
            let _ = std::fs::remove_file(&partial);
            return json!({
                "type": "oopbot_result",
                "ok": false,
                "code": "io_error",
                "error": format!("tar failed: {}", String::from_utf8_lossy(&o.stderr).trim()),
                "data": {}
            });
        }
        Err(e) => {
            let _ = std::fs::remove_file(&partial);
            return json!({
                "type": "oopbot_result",
                "ok": false,
                "code": "io_error",
                "error": format!("tar not available: {}", e),
                "data": {}
            });
        }
    }

    if let Err(e) = set_mode(&partial, 0o600) {
        let _ = std::fs::remove_file(&partial);
        return json!({
            "type": "oopbot_result",
            "ok": false,
            "code": "io_error",
            "error": format!("Failed to secure backup archive: {}", e),
            "data": {}
        });
    }
    if let Err(e) = std::fs::rename(&partial, &final_path) {
        let _ = std::fs::remove_file(&partial);
        return json!({
            "type": "oopbot_result",
            "ok": false,
            "code": "io_error",
            "error": format!("Failed to finalize backup: {}", e),
            "data": {}
        });
    }

    let info = backup_info_json(&final_path, &candidate_name);
    json!({
        "type": "oopbot_result",
        "ok": true,
        "data": {
            "backup": info,
            "corruptConfigExcluded": corrupt_config_excluded,
            "nonJsonConfigExcluded": non_json_config_excluded,
            "skippedLinks": copy_state.skipped_links,
            "skippedCredentials": copy_state.skipped_credentials
        }
    })
}

pub(super) fn handle_backup_delete(config_dir: &Path, params: &Value) -> Value {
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

pub(super) fn handle_backup_restore(
    config_dir: &Path,
    params: &Value,
    progress_cb: &mut dyn FnMut(&str, &str, usize),
) -> Value {
    let name = params["name"].as_str().unwrap_or("");
    let archive = match validate_backup_path(config_dir, name) {
        Ok(p) => p,
        Err(err_res) => return err_res,
    };
    if !archive.is_file() {
        return json!({
            "type": "oopbot_result",
            "ok": false,
            "code": "not_found",
            "error": "This backup no longer exists",
            "i18n": { "key": "backup_missing" },
            "data": {}
        });
    }

    let (_manifest, entries) = match read_backup_manifest_from_tar(&archive) {
        Ok(v) => v,
        Err((code, key, msg)) => {
            return json!({
                "type": "oopbot_result",
                "ok": false,
                "code": code,
                "error": msg,
                "i18n": { "key": key },
                "data": {}
            });
        }
    };
    if let Err((code, key, msg)) = validate_backup_entries(&entries) {
        return json!({
            "type": "oopbot_result",
            "ok": false,
            "code": code,
            "error": msg,
            "i18n": { "key": key },
            "data": {}
        });
    }

    sweep_stale_backup_staging(config_dir);
    // Kunci legacy-satunya yang sedang hidup dimigrasi ke auth
    // sebelum restore mengganti models — restore tidak menghapus
    // kredensial aktif permanen. Gagal migrasi = restore berhenti,
    // keadaan lama utuh.
    if let Err(e) = crate::config::store::cleanup_legacy_credential_copies(config_dir) {
        return json!({
            "type": "oopbot_result",
            "ok": false,
            "code": "io_error",
            "error": format!("Failed to migrate legacy credentials before restore: {}", e),
            "data": {}
        });
    }

    let parent = config_dir.parent().unwrap_or(config_dir);
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let id = format!("{}-{}-{}", epoch_ms(), std::process::id(), seq);
    let staging = parent.join(format!(
        "{}.restore-{}",
        config_dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("agent"),
        id
    ));
    let old_dir = parent.join(format!(
        "{}.old-{}",
        config_dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("agent"),
        id
    ));
    if let Err(e) = std::fs::create_dir_all(&staging)
        .and_then(|_| set_mode(&staging, 0o700).map_err(std::io::Error::other))
    {
        return json!({
            "type": "oopbot_result",
            "ok": false,
            "code": "io_error",
            "error": format!("Failed to create restore staging folder: {}", e),
            "data": {}
        });
    }
    let abort = |staging: &Path, code: &str, msg: String| -> Value {
        let cleanup_note = match std::fs::remove_dir_all(staging) {
            Ok(()) => String::new(),
            Err(e) => format!("; staging retained at {}: {}", staging.display(), e),
        };
        json!({
            "type": "oopbot_result",
            "ok": false,
            "code": code,
            "error": format!("{}{}", msg, cleanup_note),
            "data": {}
        })
    };

    // Link tidak diekstrak sama sekali: symlink direktori di
    // arsip tidak boleh menjadi jalan tulis keluar staging untuk
    // entri berikutnya. Hardlink juga dilewati.
    let archive_links = match tar_link_entries(&archive) {
        Ok(v) => v,
        Err(e) => {
            return abort(
                &staging,
                "bad_backup",
                format!("Cannot verify backup links, restore stopped: {}", e),
            )
        }
    };
    let mut tar_cmd = std::process::Command::new("tar");
    tar_cmd.arg("-xzf").arg(&archive);
    for rel in &archive_links {
        let escaped = tar_exclude_escape(rel);
        tar_cmd.arg(format!("--exclude=config/{}", escaped));
        tar_cmd.arg(format!("--exclude=config/{}/*", escaped));
    }
    let tar_x = tar_cmd.arg("-C").arg(&staging).output();
    match tar_x {
        Ok(o) if o.status.success() => {}
        Ok(o) => {
            return abort(
                &staging,
                "bad_backup",
                format!(
                    "The backup is damaged: {}",
                    String::from_utf8_lossy(&o.stderr).trim()
                ),
            );
        }
        Err(e) => return abort(&staging, "io_error", format!("tar failed: {}", e)),
    }

    let staged_config = staging.join("config");
    // Backup lama mungkin membawa kunci/link: entri kredensial dan
    // conflicts/ di kedalaman berapa pun, symlink, dan hardlink
    // dibuang dari staged (tidak pernah mendarat); semua JSON
    // config dibersihkan. Kegagalan apa pun berhenti sebelum
    // pohon hidup disentuh.
    let (credentials_skipped, skipped_links) =
        match purge_staged_credentials(&staged_config, &archive_links) {
            Ok(v) => v,
            Err(e) => {
                return abort(
                    &staging,
                    "io_error",
                    format!("Failed to purge credentials from staged restore: {}", e),
                )
            }
        };
    let (corrupt_config_skipped, non_json_config_skipped) = match strip_staged_tree(&staged_config) {
        Ok(v) => v,
        Err(e) => {
            return abort(
                &staging,
                "io_error",
                format!("Failed to strip credentials from staged restore: {}", e),
            )
        }
    };
    progress_cb(
        "Restoring configuration",
        "backup_progress_restored",
        entries.len().saturating_sub(1),
    );

    if let Err(e) = std::fs::create_dir_all(config_dir)
        .and_then(|_| std::fs::create_dir_all(&old_dir))
        .and_then(|_| set_mode(&old_dir, 0o700).map_err(std::io::Error::other))
    {
        return abort(
            &staging,
            "io_error",
            format!("Failed to prepare restore folders: {}", e),
        );
    }
    // Entri system/ yang tak pernah diganti (sesi/bin/tmp/log,
    // karantina, lock, kredensial aktif) disisihkan dulu. Setiap
    // rename diperiksa: gagal preserve = berhenti sebelum pohon
    // hidup diganti, yang sudah tersisih dikembalikan.
    let preserve_dir = old_dir.join(".system-preserve");
    let system_dir = crate::common::system_dir::effective_machine_dir(config_dir);
    let mut preserve_error: Option<String> = None;
    for name in BACKUP_SYSTEM_EXCLUDED {
        let current = system_dir.join(name);
        if current.symlink_metadata().is_ok() {
            if let Err(e) = std::fs::create_dir_all(&preserve_dir)
                .and_then(|_| std::fs::rename(&current, preserve_dir.join(name)))
            {
                preserve_error = Some(format!("preserve system/{}: {}", name, e));
                break;
            }
        }
    }
    if preserve_error.is_none() {
        for name in BACKUP_CREDENTIAL_EXCLUDED {
            let current = config_dir.join(name);
            if current.symlink_metadata().is_ok() && !preserve_dir.join(name).exists() {
                if let Err(e) = std::fs::create_dir_all(&preserve_dir)
                    .and_then(|_| std::fs::rename(&current, preserve_dir.join(name)))
                {
                    preserve_error = Some(format!("preserve {}: {}", name, e));
                    break;
                }
            }
        }
    }
    if let Some(msg) = preserve_error {
        let rollback = restore_preserved_system(config_dir, &preserve_dir);
        if rollback.is_ok() {
            let _ = std::fs::remove_dir_all(&old_dir);
        }
        return abort(
            &staging,
            "io_error",
            format!(
                "Failed to {} (restore not started){}",
                msg,
                rollback
                    .err()
                    .map(|e| format!(
                        "; preserved entries retained in {}: {}",
                        preserve_dir.display(),
                        e
                    ))
                    .unwrap_or_default()
            ),
        );
    }

    // Pohon hidup non-excluded pindah ke old_dir; gagal rename di
    // sini juga berhenti + rollback, bukan lanjut setengah.
    let mut moved_old: Vec<String> = Vec::new();
    let mut move_error: Option<String> = None;
    match std::fs::read_dir(config_dir) {
        Ok(cur_entries) => {
            for entry in cur_entries.flatten() {
                let ename = entry.file_name().to_string_lossy().to_string();
                if BACKUP_EXCLUDED.contains(&ename.as_str()) {
                    continue;
                }
                match std::fs::rename(entry.path(), old_dir.join(&ename)) {
                    Ok(()) => moved_old.push(ename),
                    Err(e) => {
                        move_error = Some(format!("move {} aside: {}", ename, e));
                        break;
                    }
                }
            }
        }
        Err(e) => move_error = Some(format!("read config dir: {}", e)),
    }
    if let Some(msg) = move_error {
        for ename in &moved_old {
            let _ = std::fs::rename(old_dir.join(ename), config_dir.join(ename));
        }
        let rollback = restore_preserved_system(config_dir, &preserve_dir);
        return abort(
            &staging,
            "io_error",
            format!(
                "Failed to {} (restore rolled back){}",
                msg,
                rollback
                    .err()
                    .map(|e| format!(
                        "; preserved entries retained in {}: {}",
                        preserve_dir.display(),
                        e
                    ))
                    .unwrap_or_default()
            ),
        );
    }

    let mut landed: Vec<String> = Vec::new();
    let mut land_error: Option<String> = None;
    match std::fs::read_dir(&staged_config) {
        Ok(restored_entries) => {
            for entry in restored_entries.flatten() {
                let ename = entry.file_name().to_string_lossy().to_string();
                if BACKUP_EXCLUDED.contains(&ename.as_str()) {
                    continue;
                }
                match std::fs::rename(entry.path(), config_dir.join(&ename)) {
                    Ok(()) => landed.push(ename),
                    Err(e) => {
                        land_error = Some(format!("move {} into place: {}", ename, e));
                        break;
                    }
                }
            }
        }
        Err(e) => land_error = Some(format!("read staged config: {}", e)),
    }
    if let Some(msg) = land_error {
        for ename in &landed {
            let _ = std::fs::remove_dir_all(config_dir.join(ename));
            let _ = std::fs::remove_file(config_dir.join(ename));
        }
        for ename in &moved_old {
            let _ = std::fs::rename(old_dir.join(ename), config_dir.join(ename));
        }
        let rollback = restore_preserved_system(config_dir, &preserve_dir);
        return abort(
            &staging,
            "io_error",
            format!(
                "Failed to {} (restore rolled back){}",
                msg,
                rollback
                    .err()
                    .map(|e| format!(
                        "; preserved entries retained in {}: {}",
                        preserve_dir.display(),
                        e
                    ))
                    .unwrap_or_default()
            ),
        );
    }

    // Preserve kembali: gagal di sini tidak boleh menghapus
    // old_dir — auth aktif masih di dalamnya. Laporkan jujur
    // dengan path retensi; sapuan staging tua membersihkan
    // sesudah pemulihan manual.
    if let Err(e) = restore_preserved_system(config_dir, &preserve_dir) {
        return json!({
            "type": "oopbot_result",
            "ok": false,
            "code": "io_error",
            "error": format!(
                "Restore landed but preserved credentials could not be put back: {}; retained at {}",
                e,
                preserve_dir.display()
            ),
            "data": { "restored": true, "preservedRetained": preserve_dir.to_string_lossy() }
        });
    }
    for dir in [&old_dir, &staging] {
        if let Err(e) = std::fs::remove_dir_all(dir) {
            return json!({
                "type": "oopbot_result",
                "ok": false,
                "code": "io_error",
                "error": format!(
                    "Restore landed but staging cleanup failed: {}; retained at {}",
                    e,
                    dir.display()
                ),
                "data": { "restored": true, "stagingRetained": dir.to_string_lossy() }
            });
        }
    }
    crate::common::system_dir::migrate_machine_entries_best_effort(config_dir);
    crate::config::store::cleanup_legacy_credential_copies_best_effort(config_dir);

    json!({
        "type": "oopbot_result",
        "ok": true,
        "data": {
            "credentialsSkipped": credentials_skipped,
            "corruptConfigSkipped": corrupt_config_skipped,
            "nonJsonConfigSkipped": non_json_config_skipped,
            "skippedLinks": skipped_links
        }
    })
}

fn tar_exclude_escape(rel: &str) -> String {
    // Pola --exclude adalah glob fnmatch: nama berisi [ ] * ?
    // tidak boleh mengubah arti pola pengecualian link.
    let mut out = String::with_capacity(rel.len());
    for c in rel.chars() {
        if matches!(c, '[' | ']' | '*' | '?' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Entri link (symlink/hardlink) di arsip, dari `tar -tvzf`.
/// Hardlink hasil ekstrak tampak berkas biasa, jadi daftar ini
/// satu-satunya cara mengenalinya sebelum mendarat. Deteksi
/// gagal = Err dan restore berhenti (fail-closed, Major Lina):
/// daftar kosong karena tar gagal bukan bukti tanpa link.
pub(super) fn tar_link_entries(archive: &Path) -> Result<Vec<String>, String> {
    let out = std::process::Command::new("tar")
        .arg("-tvzf")
        .arg(archive)
        .output()
        .map_err(|e| format!("tar failed: {}", e))?;
    if !out.status.success() {
        return Err(format!(
            "tar listing failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let mut links = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let kind = line.chars().next().unwrap_or('-');
        if kind != 'l' && kind != 'h' {
            continue;
        }
        // mode owner size YYYY-MM-DD HH:MM name [-> target|link to target]
        let parts: Vec<&str> = line.split_whitespace().collect();
        let name_owned = parts.get(5..).map(|p| p.join(" ")).unwrap_or_default();
        let name = name_owned.trim();
        if name.is_empty() {
            return Err(format!("unparseable link entry: {}", line));
        }
        let (name, target) = match name.split_once(" link to ") {
            Some((n, t)) => (n, Some(t)),
            None => (name.split(" -> ").next().unwrap_or(name), None),
        };
        let mut recognized = false;
        for candidate in [Some(name), target].into_iter().flatten() {
            let candidate = candidate.trim().trim_start_matches("./");
            if let Some(rel) = candidate.strip_prefix("config/") {
                links.push(rel.to_string());
                recognized = true;
            }
        }
        if !recognized {
            return Err(format!("link entry outside config/: {}", line));
        }
    }
    Ok(links)
}

/// Buang dari staged restore: auth.json/.env/conflicts di
/// kedalaman berapa pun, symlink/non-reguler, dan entri link
/// arsip. Kegagalan hapus = Err (restore berhenti), bukan
/// "skipped" sambil tetap mendarat.
fn purge_staged_credentials(
    staged_config: &Path,
    archive_links: &[String],
) -> Result<(Vec<String>, Vec<String>), String> {
    let mut credentials_skipped = Vec::new();
    let mut skipped_links: Vec<String> = archive_links.to_vec();
    for rel in archive_links {
        let path = staged_config.join(rel);
        if path.symlink_metadata().is_ok() {
            remove_any(&path)?;
        }
    }
    fn walk(
        dir: &Path,
        rel: &Path,
        credentials: &mut Vec<String>,
        links: &mut Vec<String>,
    ) -> Result<(), String> {
        let entries = std::fs::read_dir(dir)
            .map_err(|e| format!("{}: {}", dir.display(), e))?;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            let child_rel = rel.join(&name);
            let meta = path
                .symlink_metadata()
                .map_err(|e| format!("{}: {}", child_rel.display(), e))?;
            let is_link = meta.file_type().is_symlink();
            if is_credential_file_name(&name) || name == "conflicts" {
                remove_any(&path)?;
                credentials.push(child_rel.to_string_lossy().to_string());
            } else if is_link || (!meta.is_dir() && !meta.is_file()) {
                remove_any(&path)?;
                links.push(child_rel.to_string_lossy().to_string());
            } else if meta.is_dir() {
                walk(&path, &child_rel, credentials, links)?;
            }
        }
        Ok(())
    }
    walk(
        staged_config,
        Path::new(""),
        &mut credentials_skipped,
        &mut skipped_links,
    )?;
    credentials_skipped.sort();
    credentials_skipped.dedup();
    skipped_links.sort();
    skipped_links.dedup();
    Ok((credentials_skipped, skipped_links))
}

fn remove_any(path: &Path) -> Result<(), String> {
    let meta = path
        .symlink_metadata()
        .map_err(|e| format!("{}: {}", path.display(), e))?;
    let res = if meta.is_dir() && !meta.file_type().is_symlink() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    res.map_err(|e| format!("{}: {}", path.display(), e))
}

/// Bersihkan semua JSON config staged (root + system/**):
/// field kredensial pola-nama + URL tertanam dibuang; JSON
/// korup/non-objek di area config dihapus dan disebut.
/// Config non-JSON tidak bisa di-strip: format config lazim
/// (toml/yaml/yml/ini/conf/properties/cfg/xml) dikecualikan di
/// mana pun di luar area pengguna, dan di dalam `system/`
/// default-nya terbalik — semua non-JSON selain `.md`
/// dikecualikan dan disebut, bukan disalin verbatim
/// (formal #60, re-audit delta5: properties/cfg/xml/txt).
/// Kegagalan tulis/hapus = Err, pemanggil berhenti.
fn strip_staged_tree(
    staged_config: &Path,
) -> Result<(Vec<String>, Vec<String>), String> {
    let mut corrupt = Vec::new();
    let mut non_json = Vec::new();
    fn walk(
        dir: &Path,
        rel: &Path,
        corrupt: &mut Vec<String>,
        non_json: &mut Vec<String>,
    ) -> Result<(), String> {
        let entries = std::fs::read_dir(dir)
            .map_err(|e| format!("{}: {}", dir.display(), e))?;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            let child_rel = rel.join(&name);
            let is_link = path
                .symlink_metadata()
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false);
            if is_link {
                continue;
            }
            if path.is_dir() {
                walk(&path, &child_rel, corrupt, non_json)?;
                continue;
            }
            // Area config mesin: semua JSON kecuali berkas
            // pengguna di workspace/memori/data.
            let user_area = child_rel.starts_with("workspace")
                || child_rel.starts_with("memori")
                || child_rel.starts_with("data");
            if user_area {
                continue;
            }
            let lower = name.to_lowercase();
            if lower.ends_with(".json") {
                if strip_staged_credentials(&path)? {
                    corrupt.push(child_rel.to_string_lossy().to_string());
                }
            } else if [
                ".toml",
                ".yaml",
                ".yml",
                ".ini",
                ".conf",
                ".properties",
                ".cfg",
                ".xml",
            ]
            .iter()
            .any(|ext| lower.ends_with(ext))
                || (child_rel.starts_with("system") && !lower.ends_with(".md"))
            {
                std::fs::remove_file(&path)
                    .map_err(|e| format!("{}: {}", path.display(), e))?;
                non_json.push(child_rel.to_string_lossy().to_string());
            }
        }
        Ok(())
    }
    walk(staged_config, Path::new(""), &mut corrupt, &mut non_json)?;
    corrupt.sort();
    non_json.sort();
    Ok((corrupt, non_json))
}

/// Satu berkas staged: `Ok(true)` = korup, sudah dihapus,
/// pemanggil menyebutnya. `Err` = gagal strip/hapus.
fn strip_staged_credentials(path: &Path) -> Result<bool, String> {
    let content = match std::fs::read(path) {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("{}: {}", path.display(), e)),
    };
    if content.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(false);
    }
    let parsed = serde_json::from_slice::<Value>(&content);
    let mut value = match parsed {
        Ok(v) if v.is_object() => v,
        _ => {
            std::fs::remove_file(path).map_err(|e| format!("{}: {}", path.display(), e))?;
            return Ok(true);
        }
    };
    let before = value.clone();
    crate::config::store::strip_credential_fields(&mut value);
    if value != before {
        crate::common::fs::write_json_atomic(path, &value, Some(0o600))
            .map_err(|e| format!("{}: {}", path.display(), e))?;
    }
    Ok(false)
}

/// Kembalikan entri preserve sesudah restore/rollback. Setiap
/// kegagalan adalah Err dan entri yang belum kembali tetap di
/// preserve_dir — pemanggil tidak menghapusnya.
fn restore_preserved_system(config_dir: &Path, preserve_dir: &Path) -> Result<(), String> {
    let entries = match std::fs::read_dir(preserve_dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    let system_dir = crate::common::system_dir::effective_machine_dir(config_dir);
    std::fs::create_dir_all(&system_dir).map_err(|e| e.to_string())?;
    for entry in entries.flatten() {
        let target = system_dir.join(entry.file_name());
        if target.symlink_metadata().is_ok() {
            remove_any(&target)?;
        }
        std::fs::rename(entry.path(), &target)
            .map_err(|e| format!("{}: {}", entry.file_name().to_string_lossy(), e))?;
    }
    Ok(())
}
