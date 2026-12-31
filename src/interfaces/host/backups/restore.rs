//! Restore handler: preserve system/credentials, swap
//! the live tree, land staged entries, preserve back.

use super::restore_rollback::{
    landed_failure_data, note_rollback, rollback_abort, rollback_landed, rollback_moved,
};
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
    // Entri system/ yang tak pernah diganti disisihkan dulu;
    // gagal preserve = berhenti, yang tersisih dikembalikan.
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
        let (mut failures, mut retained) = (Vec::new(), Vec::new());
        if rollback.is_ok() {
            note_rollback(
                &mut failures,
                &mut retained,
                old_dir.display().to_string(),
                old_dir.clone(),
                std::fs::remove_dir_all(&old_dir),
                true,
            );
        }
        return rollback_abort(
            &staging,
            &msg,
            true,
            &preserve_dir,
            rollback,
            failures,
            retained,
        );
    }

    // Pohon hidup non-excluded pindah ke old_dir; gagal rename di
    // sini juga berhenti + rollback, bukan lanjut setengah.
    let mut moved_old: Vec<String> = Vec::new();
    let mut move_error: Option<String> = None;
    match std::fs::read_dir(config_dir) {
        Ok(cur_entries) => {
            for entry in cur_entries {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(e) => {
                        move_error = Some(format!("read config entry: {}", e));
                        break;
                    }
                };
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
        let (failures, retained) = rollback_moved(&old_dir, config_dir, &moved_old);
        let rollback = restore_preserved_system(config_dir, &preserve_dir);
        return rollback_abort(
            &staging,
            &msg,
            false,
            &preserve_dir,
            rollback,
            failures,
            retained,
        );
    }

    let mut landed: Vec<String> = Vec::new();
    let mut land_error: Option<String> = None;
    match std::fs::read_dir(&staged_config) {
        Ok(restored_entries) => {
            for entry in restored_entries {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(e) => {
                        land_error = Some(format!("read staged entry: {}", e));
                        break;
                    }
                };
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
        let (mut failures, mut retained) = rollback_landed(config_dir, &landed);
        let (moved_failures, moved_retained) = rollback_moved(&old_dir, config_dir, &moved_old);
        failures.extend(moved_failures);
        retained.extend(moved_retained);
        let rollback = restore_preserved_system(config_dir, &preserve_dir);
        return rollback_abort(
            &staging,
            &msg,
            false,
            &preserve_dir,
            rollback,
            failures,
            retained,
        );
    }

    // Preserve kembali: gagal tidak boleh menghapus old_dir
    // (auth aktif di dalamnya); laporkan path retensi.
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
            "data": landed_failure_data("preservedRetained", &preserve_dir, "rollback_incomplete")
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
                "data": landed_failure_data("stagingRetained", dir, "staging_retained")
            });
        }
    }
    // Best-effort sesudah landing: gagalnya berkode di
    // data hasil untuk receipt, bukan senyap (formal #72).
    let notes = super::restore_best_effort::restore_best_effort_notes(config_dir);
    json!({
        "type": "oopbot_result",
        "ok": true,
        "data": notes.success_data(
            credentials_skipped,
            corrupt_config_skipped,
            non_json_config_skipped,
            skipped_links,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::super::handle_backup_create;
    use super::handle_backup_restore;
    use serde_json::json;

    fn temp_root(label: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "oopbot-{}-{}-{}",
            label,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn restore_seam_preserves_active_credentials_and_lands_user_files() {
        let root = temp_root("restore-seam");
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
