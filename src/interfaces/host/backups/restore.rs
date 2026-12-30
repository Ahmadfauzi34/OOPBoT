//! Seam handler restore Fase C langkah kedua: preserve
//! system/kredensial, swap pohon hidup, landing staged,
//! preserve kembali, dipindah verbatim dari backups.rs
//! (nol perilaku). Fase staging di restore_stage.rs.

use super::restore_stage::{restore_abort, stage_backup_restore, StagedRestore};
use super::staged_guard::restore_preserved_system;
use super::staging::set_mode;
use super::{BACKUP_CREDENTIAL_EXCLUDED, BACKUP_EXCLUDED, BACKUP_SYSTEM_EXCLUDED};
use serde_json::{json, Value};
use std::path::Path;

pub(in crate::interfaces::host) fn handle_backup_restore(
    config_dir: &Path,
    params: &Value,
    progress_cb: &mut dyn FnMut(&str, &str, usize),
) -> Value {
    let StagedRestore {
        staging,
        old_dir,
        staged_config,
        credentials_skipped,
        skipped_links,
        corrupt_config_skipped,
        non_json_config_skipped,
    } = match stage_backup_restore(config_dir, params, progress_cb) {
        Ok(v) => v,
        Err(err_res) => return err_res,
    };

    if let Err(e) = std::fs::create_dir_all(config_dir)
        .and_then(|_| std::fs::create_dir_all(&old_dir))
        .and_then(|_| set_mode(&old_dir, 0o700).map_err(std::io::Error::other))
    {
        return restore_abort(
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
        return restore_abort(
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
        return restore_abort(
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
        return restore_abort(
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

#[cfg(test)]
mod tests {
    use super::super::handle_backup_create;
    use super::handle_backup_restore;
    use serde_json::json;

    #[test]
    fn restore_seam_preserves_active_credentials_and_lands_user_files() {
        let root = std::env::temp_dir().join(format!(
            "oopbot-restore-seam-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let config = root.join("config");
        std::fs::create_dir_all(config.join("system")).unwrap();
        std::fs::create_dir_all(config.join("workspace")).unwrap();
        std::fs::write(config.join("system/settings.json"), r#"{"theme":"dark"}"#).unwrap();
        std::fs::write(config.join("system/auth.json"), r#"{"p":{"apiKey":"kunci-aktif"}}"#).unwrap();
        std::fs::write(config.join("workspace/catatan.txt"), "isi pengguna").unwrap();
        let created = handle_backup_create(&config, &mut |_, _, _| {});
        assert_eq!(created["ok"], true, "{}", created);
        let name = created["data"]["backup"]["name"].as_str().unwrap().to_string();
        std::fs::write(config.join("system/settings.json"), r#"{"theme":"rusak"}"#).unwrap();
        std::fs::write(config.join("workspace/catatan.txt"), "berubah").unwrap();
        let restored = handle_backup_restore(&config, &json!({ "name": name }), &mut |_, _, _| {});
        assert_eq!(restored["ok"], true, "{}", restored);
        assert_eq!(
            std::fs::read_to_string(config.join("system/settings.json")).unwrap(),
            r#"{"theme":"dark"}"#
        );
        assert_eq!(
            std::fs::read_to_string(config.join("workspace/catatan.txt")).unwrap(),
            "isi pengguna"
        );
        assert_eq!(
            std::fs::read_to_string(config.join("system/auth.json")).unwrap(),
            r#"{"p":{"apiKey":"kunci-aktif"}}"#
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
