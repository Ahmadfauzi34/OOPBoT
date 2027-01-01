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
// Bound text is the one shared definition in policy.rs
// (KAMBUHAN gate, audit #228); create only writes it.
use super::policy::KNOWN_CREDENTIALS_BOUND as CREDENTIALS_BOUND;

/// Pre-create migration, best-effort: create continues, but errors plus
/// quarantined entries are counted for the receipt. Names never cross.
fn migration_count(config_dir: &Path) -> usize {
    match crate::common::system_dir::migrate_machine_entries(config_dir) {
        Ok(outcome) => {
            for error in &outcome.errors {
                eprintln!("[oopbot] system/ migration partly failed: {error}");
            }
            outcome.errors.len() + outcome.quarantined
        }
        Err(error) => {
            eprintln!("[oopbot] system/ migration failed ({error}); root fallback kept");
            1
        }
    }
}

/// Receipt codes plus migration count for one create result data object.
fn receipt_data(codes: &[&str], migration_count: usize) -> Value {
    let mut codes: Vec<&str> = codes.to_vec();
    if migration_count > 0 {
        codes.push("migration_incomplete");
    }
    let mut data = json!({ "receiptCodes": codes });
    if migration_count > 0 {
        data["migrationCount"] = json!(migration_count);
    }
    data
}

/// Early failure before staging: one generic cause code in the receipt.
fn pre_staging_error(error: String, migration_count: usize) -> Value {
    json!({
        "type": "oopbot_result",
        "ok": false,
        "code": "io_error",
        "error": error,
        "data": receipt_data(&["pre_staging_failed"], migration_count)
    })
}

/// Coded create error: staging/partial that failed cleanup
/// and still exists carries staging_retained +
/// retainedPaths; clean means no staging code. A failed
/// pre-create migration is named either way.
fn create_error(error: String, retained: Vec<std::path::PathBuf>, migration_count: usize) -> Value {
    let data = super::restore_best_effort::failure_data(&["staging_retained"], &retained);
    // The code is only valid with real retention;
    // failure_data already filtered, empty means clean.
    let mut data = if data["retainedPaths"].as_array().is_some_and(|a| !a.is_empty()) {
        data
    } else {
        json!({ "receiptCodes": [], "retainedPaths": [] })
    };
    if migration_count > 0 {
        if let Some(codes) = data["receiptCodes"].as_array_mut() {
            codes.push(json!("migration_incomplete"));
        }
        data["migrationCount"] = json!(migration_count);
    }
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
    let migration_count = migration_count(config_dir);
    sweep_stale_backup_staging(config_dir);
    if let Err(e) = crate::config::store::cleanup_legacy_credential_copies(config_dir) {
        return pre_staging_error(
            format!("Failed to migrate legacy credentials before backup: {}", e),
            migration_count,
        );
    }
    let dir = backups_dir(config_dir);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return pre_staging_error(
            format!("Failed to create backups directory: {}", e),
            migration_count,
        );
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
            migration_count,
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
            migration_count,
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
            migration_count,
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
                migration_count,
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
            migration_count,
        );
    }
    match tar_out {
        Ok(o) if o.status.success() => {}
        Ok(o) => {
            let _ = std::fs::remove_file(&partial);
            return create_error(
                format!("tar failed: {}", String::from_utf8_lossy(&o.stderr).trim()),
                vec![partial.clone()],
                migration_count,
            );
        }
        Err(e) => {
            let _ = std::fs::remove_file(&partial);
            return create_error(
                format!("tar not available: {}", e),
                vec![partial.clone()],
                migration_count,
            );
        }
    }

    if let Err(e) = set_mode(&partial, 0o600) {
        let _ = std::fs::remove_file(&partial);
        return create_error(
            format!("Failed to secure backup archive: {}", e),
            vec![partial.clone()],
            migration_count,
        );
    }
    if let Err(e) = std::fs::rename(&partial, &final_path) {
        let _ = std::fs::remove_file(&partial);
        return create_error(
            format!("Failed to finalize backup: {}", e),
            vec![partial.clone()],
            migration_count,
        );
    }

    let info = backup_info_json(&final_path, &candidate_name);
    // Skip lists cap at 16 names; counts stay whole and a
    // truncated/lossy list is named, never silent.
    let capped = super::restore_best_effort::capped_names;
    let (credentials, credentials_count, credentials_named) =
        capped(&copy_state.skipped_credentials);
    let (corrupt, corrupt_count, corrupt_named) = capped(&corrupt_config_excluded);
    let (non_json, non_json_count, non_json_named) = capped(&non_json_config_excluded);
    let (links, links_count, links_named) = capped(&copy_state.skipped_links);
    let mut extra_codes: Vec<&str> = Vec::new();
    if corrupt_count > 0 {
        extra_codes.push("corrupt_config_skipped");
    }
    if credentials_named || corrupt_named || non_json_named || links_named {
        extra_codes.push("codes_truncated");
    }
    let receipt = receipt_data(&extra_codes, migration_count);
    let mut data = json!({
        "backup": info,
        // Hasil backup menampilkan batasnya (debt Lina):
        // tanpa ini "ok" + daftar skip terbaca seolah
        // backup tanpa kunci absolut.
        "credentialsExcluded": CREDENTIALS_EXCLUDED,
        "credentialsBound": CREDENTIALS_BOUND,
        "corruptConfigExcluded": corrupt,
        "corruptConfigSkippedCount": corrupt_count,
        "nonJsonConfigExcluded": non_json,
        "nonJsonConfigSkippedCount": non_json_count,
        "skippedLinks": links,
        "skippedLinksCount": links_count,
        "skippedCredentialsCount": credentials_count,
        "skippedCredentialPatternFiles": credentials,
        "skippedCredentials": credentials,
        "receiptCodes": receipt["receiptCodes"],
    });
    // Clean create omits migrationCount instead of sending null.
    if migration_count > 0 {
        data["migrationCount"] = receipt["migrationCount"].clone();
    }
    json!({
        "type": "oopbot_result",
        "ok": true,
        "data": data
    })
}



#[cfg(test)]
mod tests;
