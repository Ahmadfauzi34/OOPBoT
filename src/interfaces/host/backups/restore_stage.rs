//! Seam fase staging restore Fase C: validasi arsip,
//! ekstrak tar tanpa link, purge/strip kredensial staged,
//! dipindah verbatim dari backups.rs (nol perilaku).
//! Langkah pertama penyempitan restore; handler sisa
//! preserve/swap/landing tetap di backups.rs.

use super::super::TMP_SEQ;
use super::staged_guard::{purge_staged_credentials, strip_staged_tree};
use super::staging::{set_mode, sweep_stale_backup_staging};
use super::tar_guard::tar_exclude_escape;
use super::{read_backup_manifest_from_tar, tar_link_entries, validate_backup_entries, validate_backup_path};
use crate::common::time::epoch_ms;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub(super) struct StagedRestore {
    pub(super) staging: PathBuf,
    pub(super) old_dir: PathBuf,
    pub(super) staged_config: PathBuf,
    pub(super) credentials_skipped: Vec<String>,
    pub(super) skipped_links: Vec<String>,
    pub(super) corrupt_config_skipped: Vec<String>,
    pub(super) non_json_config_skipped: Vec<String>,
}

pub(super) fn restore_abort(staging: &Path, code: &str, msg: String) -> Value {
    restore_abort_coded(staging, code, msg, &[], &[])
}

/// Coded abort; retained staging is named first so the
/// cap cannot bury the path the text and code claim.
pub(super) fn restore_abort_coded(
    staging: &Path,
    code: &str,
    msg: String,
    codes: &[&'static str],
    retained: &[PathBuf],
) -> Value {
    let mut codes: Vec<&'static str> = codes.to_vec();
    let mut retained: Vec<PathBuf> = retained.to_vec();
    let cleanup_note = match std::fs::remove_dir_all(staging) {
        Ok(()) => String::new(),
        Err(e) => {
            if staging.symlink_metadata().is_ok() {
                codes.push("staging_retained");
                retained.insert(0, staging.to_path_buf());
                format!("; staging retained at {}: {}", staging.display(), e)
            } else {
                String::new()
            }
        }
    };
    let mut data = super::restore_best_effort::failure_data(&codes, &retained);
    // Staging may vanish before recording; then claim neither text nor code.
    let staging_named = data
        .get("retainedPaths")
        .and_then(|paths| paths.as_array())
        .is_some_and(|paths| paths.iter().any(|p| p.as_str() == Some(&staging.to_string_lossy())));
    let cleanup_note = if staging_named { cleanup_note } else { String::new() };
    if !staging_named {
        if let Some(list) = data.get_mut("receiptCodes").and_then(|c| c.as_array_mut()) {
            list.retain(|c| c.as_str() != Some("staging_retained"));
        }
    }
    json!({
        "type": "oopbot_result",
        "ok": false,
        "code": code,
        "error": format!("{}{}", msg, cleanup_note),
        "data": data
    })
}

pub(super) fn stage_backup_restore(
    config_dir: &Path,
    params: &Value,
    progress_cb: &mut dyn FnMut(&str, &str, usize),
) -> Result<StagedRestore, Value> {
    let name = params["name"].as_str().unwrap_or("");
    let archive = match validate_backup_path(config_dir, name) {
        Ok(p) => p,
        Err(err_res) => return Err(err_res),
    };
    if !archive.is_file() {
        return Err(json!({
            "type": "oopbot_result",
            "ok": false,
            "code": "not_found",
            "error": "This backup no longer exists",
            "i18n": { "key": "backup_missing" },
            "data": {}
        }));
    }

    let (_manifest, entries) = match read_backup_manifest_from_tar(&archive) {
        Ok(v) => v,
        Err((code, key, msg)) => {
            return Err(json!({
                "type": "oopbot_result",
                "ok": false,
                "code": code,
                "error": msg,
                "i18n": { "key": key },
                "data": {}
            }));
        }
    };
    if let Err((code, key, msg)) = validate_backup_entries(&entries) {
        return Err(json!({
            "type": "oopbot_result",
            "ok": false,
            "code": code,
            "error": msg,
            "i18n": { "key": key },
            "data": {}
        }));
    }

    sweep_stale_backup_staging(config_dir);
    // Kunci legacy-satunya yang sedang hidup dimigrasi ke auth
    // sebelum restore mengganti models — restore tidak menghapus
    // kredensial aktif permanen. Gagal migrasi = restore berhenti,
    // keadaan lama utuh.
    if let Err(e) = crate::config::store::cleanup_legacy_credential_copies(config_dir) {
        return Err(json!({
            "type": "oopbot_result",
            "ok": false,
            "code": "io_error",
            "error": format!("Failed to migrate legacy credentials before restore: {}", e),
            "data": {}
        }));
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
        return Err(json!({
            "type": "oopbot_result",
            "ok": false,
            "code": "io_error",
            "error": format!("Failed to create restore staging folder: {}", e),
            "data": {}
        }));
    }

    // Link tidak diekstrak sama sekali: symlink direktori di
    // arsip tidak boleh menjadi jalan tulis keluar staging untuk
    // entri berikutnya. Hardlink juga dilewati.
    let archive_links = match tar_link_entries(&archive) {
        Ok(v) => v,
        Err(e) => {
            return Err(restore_abort(
                &staging,
                "bad_backup",
                format!("Cannot verify backup links, restore stopped: {}", e),
            ))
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
            return Err(restore_abort(
                &staging,
                "bad_backup",
                format!(
                    "The backup is damaged: {}",
                    String::from_utf8_lossy(&o.stderr).trim()
                ),
            ));
        }
        Err(e) => return Err(restore_abort(&staging, "io_error", format!("tar failed: {}", e))),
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
                return Err(restore_abort(
                    &staging,
                    "io_error",
                    format!("Failed to purge credentials from staged restore: {}", e),
                ))
            }
        };
    let (corrupt_config_skipped, non_json_config_skipped) = match strip_staged_tree(&staged_config) {
        Ok(v) => v,
        Err(e) => {
            return Err(restore_abort(
                &staging,
                "io_error",
                format!("Failed to strip credentials from staged restore: {}", e),
            ))
        }
    };
    progress_cb(
        "Restoring configuration",
        "backup_progress_restored",
        entries.len().saturating_sub(1),
    );
    Ok(StagedRestore {
        staging,
        old_dir,
        staged_config,
        credentials_skipped,
        skipped_links,
        corrupt_config_skipped,
        non_json_config_skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::{restore_abort, restore_abort_coded, stage_backup_restore};
    use serde_json::json;

    #[test]
    fn abort_notfound_claims_no_retention_present_keeps_both() {
        let root = std::env::temp_dir().join(format!(
            "oopbot-restore-abort-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        // Staging already gone: no retained text, no code.
        let gone = restore_abort(&root.join("gone"), "io_error", "Restore stopped".into());
        assert_eq!(gone["error"], "Restore stopped", "{}", gone);
        assert_eq!(gone["data"], json!({}), "{}", gone);
        // Staging still present (a file cleanup cannot remove
        // as a folder): text and code both kept.
        let present = root.join("present");
        std::fs::write(&present, "x").unwrap();
        let kept = restore_abort(&present, "io_error", "Restore stopped".into());
        let text = format!("staging retained at {}", present.display());
        assert!(kept["error"].as_str().unwrap().contains(&text), "{}", kept);
        assert_eq!(kept["data"]["receiptCodes"], json!(["staging_retained"]), "{}", kept);
        assert_eq!(kept["data"]["retainedPaths"], json!([present.to_string_lossy()]), "{}", kept);
        // Cap cell: 16 caller paths cannot bury staging.
        let caller: Vec<_> = (0..16)
            .map(|i| {
                let path = root.join(format!("kept-{i}"));
                std::fs::write(&path, "x").unwrap();
                path
            })
            .collect();
        let capped = restore_abort_coded(&present, "io_error", "Restore stopped".into(), &[], &caller);
        let paths = capped["data"]["retainedPaths"].as_array().unwrap();
        assert_eq!(paths.len(), 16, "{}", capped);
        assert_eq!(paths[0], present.to_string_lossy().as_ref(), "{}", capped);
        // The dropped caller tail is coded, not silent.
        assert_eq!(
            capped["data"]["receiptCodes"],
            json!(["staging_retained", "retained_truncated"]),
            "{}",
            capped
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_stage_seam_purges_staged_credentials_before_landing() {
        let root = std::env::temp_dir().join(format!(
            "oopbot-restore-stage-seam-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let config = root.join("agent");
        std::fs::create_dir_all(config.join("system")).unwrap();
        std::fs::create_dir_all(root.join("backups")).unwrap();
        std::fs::write(config.join("system/settings.json"), r#"{"theme":"live"}"#).unwrap();
        let stage = root.join("old-stage");
        std::fs::create_dir_all(stage.join("config/system")).unwrap();
        std::fs::create_dir_all(stage.join("config/workspace")).unwrap();
        std::fs::write(
            stage.join("manifest.json"),
            r#"{"format":"oopbot-config-backup","version":1,"createdAt":"2026-01-01T00:00:00Z","oopbotVersion":"0.5.49"}"#,
        )
        .unwrap();
        std::fs::write(
            stage.join("config/system/auth.json"),
            r#"{"google":{"type":"api_key","apiKey":"old-secret"}}"#,
        )
        .unwrap();
        std::fs::write(
            stage.join("config/system/models.json"),
            r#"{"providers":{"google":{"baseUrl":"https://old.test","apiKey":"old-secret"}}}"#,
        )
        .unwrap();
        std::fs::write(stage.join("config/workspace/catatan.txt"), "isi pengguna").unwrap();
        let archive = root.join("backups/oopbot-config-old.tar.gz");
        let tar = std::process::Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(&stage)
            .arg("manifest.json")
            .arg("config")
            .output()
            .unwrap();
        assert!(tar.status.success());
        let staged = stage_backup_restore(
            &config,
            &json!({ "name": "oopbot-config-old.tar.gz" }),
            &mut |_, _, _| {},
        )
        .unwrap_or_else(|e| panic!("{}", e));
        assert_eq!(staged.credentials_skipped, vec!["system/auth.json".to_string()]);
        assert!(!staged.staged_config.join("system/auth.json").exists());
        let models =
            std::fs::read_to_string(staged.staged_config.join("system/models.json")).unwrap();
        assert!(!models.contains("old-secret"), "{}", models);
        assert!(models.contains("old.test"), "{}", models);
        assert_eq!(
            std::fs::read_to_string(staged.staged_config.join("workspace/catatan.txt")).unwrap(),
            "isi pengguna"
        );
        // Pohon hidup belum disentuh fase staging.
        assert_eq!(
            std::fs::read_to_string(config.join("system/settings.json")).unwrap(),
            r#"{"theme":"live"}"#
        );
        let _ = std::fs::remove_dir_all(&staged.staging);
        let _ = std::fs::remove_dir_all(&root);
    }
}
