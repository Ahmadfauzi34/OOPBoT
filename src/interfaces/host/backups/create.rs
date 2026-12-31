//! Seam create Fase C: handler pembuatan backup, dipindah
//! verbatim dari backups.rs (nol perilaku). Stamp+copy tree
//! menyusul sebagai berkas sendiri; create.rs tidak ditambahi
//! copy agar hasil akhir tidak melewati 350.

use super::super::{write_json_file, TMP_SEQ};
use super::staged_guard::strip_staged_tree;
use super::staging::{set_mode, sweep_stale_backup_staging};
use super::{
    backup_info_json, backups_dir, compact_iso_stamp, copy_config_tree, CopyState, BACKUP_FORMAT,
    BACKUP_VERSION,
};
use crate::common::time::iso_now;
use serde_json::{json, Value};
use std::path::Path;

/// Batas klaim backup-tanpa-kunci, satu kata untuk manifest
/// dan hasil create agar dua permukaan tidak berpisah:
/// yang dikecualikan berkas kredensial dikenal + field
/// pola-nama di JSON config mesin; area pengguna
/// workspace/memori/data disalin verbatim dan rahasia
/// bernama netral di luar pola tidak dikenali
/// (formal #60/#61, debt klaim permukaan).
const CREDENTIALS_EXCLUDED: &str = "known-credential-files-and-fields";
const CREDENTIALS_BOUND: &str =
    "known patterns only; workspace/memori/data copied verbatim, neutral-named secrets not recognized";

/// Coded create error: staging/partial that failed cleanup
/// and still exists carries staging_retained +
/// retainedPaths; clean means empty data.
fn create_error(error: String, retained: Vec<std::path::PathBuf>) -> Value {
    let data = super::restore_best_effort::failure_data(&["staging_retained"], &retained);
    // The code is only valid with real retention;
    // failure_data already filtered, empty means clean.
    let data = if data["retainedPaths"].as_array().is_some_and(|a| !a.is_empty()) {
        data
    } else {
        json!({})
    };
    json!({
        "type": "oopbot_result",
        "ok": false,
        "code": "io_error",
        "error": error,
        "data": data
    })
}

pub(in crate::interfaces::host) fn handle_backup_create(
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

    // Cleanup failure is not silent: retention candidates
    // are returned, failure_data keeps only existing ones.
    let cleanup = |staging: &Path, partial: &Path| {
        let _ = std::fs::remove_dir_all(staging);
        let _ = std::fs::remove_file(partial);
        vec![staging.to_path_buf(), partial.to_path_buf()]
    };

    if let Err(e) = std::fs::create_dir_all(staging.join("config"))
        .and_then(|_| set_mode(&staging, 0o700).map_err(std::io::Error::other))
        .and_then(|_| set_mode(&staging.join("config"), 0o700).map_err(std::io::Error::other))
    {
        return create_error(
            format!("Failed to stage backup: {}", e),
            cleanup(&staging, &partial),
        );
    }

    let created_at = iso_now();
    let manifest = json!({
        "format": BACKUP_FORMAT,
        "version": BACKUP_VERSION,
        "createdAt": created_at,
        "oopbotVersion": env!("CARGO_PKG_VERSION"),
        // Bukan klaim absolut (formal #60): batas yang sama
        // persis dinyatakan di hasil create, bukan hanya di
        // dalam arsip.
        "credentialsExcluded": CREDENTIALS_EXCLUDED,
        "credentialsBound": CREDENTIALS_BOUND,
    });
    if let Err(e) = write_json_file(&staging.join("manifest.json"), &manifest) {
        return create_error(
            format!("Failed to write backup manifest: {}", e),
            cleanup(&staging, &partial),
        );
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
        return create_error(
            format!("Failed to copy configuration: {}", e),
            cleanup(&staging, &partial),
        );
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
            return create_error(
                format!("Failed to strip credentials from staged backup: {}", e),
                cleanup(&staging, &partial),
            );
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
        return create_error(
            format!("Failed to remove backup staging {}: {}", staging.display(), e),
            vec![staging.clone(), partial.clone()],
        );
    }
    match tar_out {
        Ok(o) if o.status.success() => {}
        Ok(o) => {
            let _ = std::fs::remove_file(&partial);
            return create_error(
                format!("tar failed: {}", String::from_utf8_lossy(&o.stderr).trim()),
                vec![partial.clone()],
            );
        }
        Err(e) => {
            let _ = std::fs::remove_file(&partial);
            return create_error(format!("tar not available: {}", e), vec![partial.clone()]);
        }
    }

    if let Err(e) = set_mode(&partial, 0o600) {
        let _ = std::fs::remove_file(&partial);
        return create_error(format!("Failed to secure backup archive: {}", e), vec![partial.clone()]);
    }
    if let Err(e) = std::fs::rename(&partial, &final_path) {
        let _ = std::fs::remove_file(&partial);
        return create_error(format!("Failed to finalize backup: {}", e), vec![partial.clone()]);
    }

    let info = backup_info_json(&final_path, &candidate_name);
    json!({
        "type": "oopbot_result",
        "ok": true,
        "data": {
            "backup": info,
            // Hasil backup menampilkan batasnya (debt Lina):
            // tanpa ini "ok" + daftar skip terbaca seolah
            // backup tanpa kunci absolut.
            "credentialsExcluded": CREDENTIALS_EXCLUDED,
            "credentialsBound": CREDENTIALS_BOUND,
            "corruptConfigExcluded": corrupt_config_excluded,
            "nonJsonConfigExcluded": non_json_config_excluded,
            "skippedLinks": copy_state.skipped_links,
            "skippedCredentials": copy_state.skipped_credentials
        }
    })
}



#[cfg(test)]
mod tests {
    use super::{create_error, handle_backup_create};

    #[test]
    fn create_seam_archive_excludes_credentials_and_names_skips() {
        let root = std::env::temp_dir().join(format!(
            "oopbot-create-seam-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let config = root.join("config");
        std::fs::create_dir_all(config.join("system")).unwrap();
        std::fs::create_dir_all(config.join("workspace")).unwrap();
        std::fs::write(config.join("system/settings.json"), r#"{"theme":"dark","apiKey":"kunci-rahasia"}"#).unwrap();
        std::fs::write(config.join("system/auth.json"), r#"{"p":{"apiKey":"kunci-rahasia"}}"#).unwrap();
        std::fs::write(config.join(".env"), "CUSTOM_KEY=kunci-rahasia\n").unwrap();
        std::fs::write(config.join("workspace/catatan.txt"), "isi pengguna").unwrap();
        // Falsifier klaim vs batas: area pengguna verbatim,
        // termasuk berkas bernama rahasia dan apiKey di
        // workspace/models.json.
        std::fs::write(config.join("workspace/passwords.txt"), "sandi-verbatim").unwrap();
        std::fs::write(
            config.join("workspace/models.json"),
            r#"{"apiKey":"kunci-workspace"}"#,
        )
        .unwrap();
        let result = handle_backup_create(&config, &mut |_, _, _| {});
        assert_eq!(result["ok"], true, "{}", result);
        // Hasil create menampilkan batas yang sama persis
        // dengan manifest, bukan klaim absolut.
        assert_eq!(
            result["data"]["credentialsExcluded"],
            "known-credential-files-and-fields",
            "{}",
            result
        );
        assert_eq!(
            result["data"]["credentialsBound"],
            "known patterns only; workspace/memori/data copied verbatim, neutral-named secrets not recognized",
            "{}",
            result
        );
        let name = result["data"]["backup"]["name"].as_str().unwrap().to_string();
        let archive = root.join("backups").join(&name);
        assert!(archive.is_file(), "{}", archive.display());
        let listing = std::process::Command::new("tar")
            .arg("-tzf")
            .arg(&archive)
            .output()
            .unwrap();
        let listing = String::from_utf8_lossy(&listing.stdout).to_string();
        assert!(listing.contains("manifest.json"), "{}", listing);
        assert!(listing.contains("config/workspace/catatan.txt"), "{}", listing);
        assert!(!listing.contains("auth.json"), "{}", listing);
        assert!(!listing.contains(".env"), "{}", listing);
        let manifest = std::process::Command::new("tar")
            .arg("-xzOf")
            .arg(&archive)
            .arg("manifest.json")
            .output()
            .unwrap();
        let manifest = String::from_utf8_lossy(&manifest.stdout).to_string();
        assert!(
            manifest.contains("known-credential-files-and-fields"),
            "{}",
            manifest
        );
        assert!(
            manifest.contains("workspace/memori/data copied verbatim"),
            "{}",
            manifest
        );
        // Verbatim yang dinyatakan batas memang verbatim di
        // arsip: klaim tidak melebihi bukti dua arah.
        for (entry, needle) in [
            ("config/workspace/passwords.txt", "sandi-verbatim"),
            ("config/workspace/models.json", "kunci-workspace"),
        ] {
            let out = std::process::Command::new("tar")
                .arg("-xzOf")
                .arg(&archive)
                .arg(entry)
                .output()
                .unwrap();
            let body = String::from_utf8_lossy(&out.stdout).to_string();
            assert!(body.contains(needle), "{entry}: {body}");
        }
        let settings = std::process::Command::new("tar")
            .arg("-xzOf")
            .arg(&archive)
            .arg("config/system/settings.json")
            .output()
            .unwrap();
        let settings = String::from_utf8_lossy(&settings.stdout).to_string();
        assert!(!settings.contains("kunci-rahasia"), "{}", settings);
        assert!(settings.contains("dark"), "{}", settings);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn create_error_codes_only_real_retention() {
        let root = std::env::temp_dir().join(format!(
            "oopbot-create-error-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let retained = root.join("staging");
        std::fs::create_dir_all(&retained).unwrap();
        let coded = create_error("failed".into(), vec![retained.clone(), root.join("gone")]);
        assert_eq!(coded["data"]["receiptCodes"][0], "staging_retained");
        assert_eq!(
            coded["data"]["retainedPaths"],
            serde_json::json!([retained.to_string_lossy()])
        );
        let clean = create_error("failed".into(), vec![root.join("gone")]);
        assert_eq!(clean["data"], serde_json::json!({}));
        let _ = std::fs::remove_dir_all(&root);
    }
}
