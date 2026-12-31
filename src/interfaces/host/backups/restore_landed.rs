//! Post-landing finish (formal #90 candidates): the
//! restore has landed, so a preserved-credential
//! put-back or old/staging cleanup failure is a coded
//! WARNING in ok data, not an ERROR that erases the
//! landing. Its own seam so restore.rs stays under the
//! size gate (LOC boundary).

use super::restore_best_effort::{restore_best_effort_notes, LandedNotes, RestoreSkips};
use super::staged_guard::restore_preserved_system;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Retained clause only while the path truly still
/// exists; a gone path is never claimed retained.
fn retained_clause(path: &Path) -> String {
    if path.symlink_metadata().is_ok() {
        format!("; retained at {}", path.display())
    } else {
        String::new()
    }
}

/// Finish a landed restore: put preserved entries back,
/// clean old/staging, then run best-effort notes on
/// every cell. A put-back failure keeps `old_dir`
/// (it holds the preserve folder, so removing it would
/// delete the preserved credentials) and still attempts
/// staging cleanup; a cleanup failure still attempts
/// the second folder. Every failure is coded once in
/// the ok data with retained-only-existing paths and a
/// `landedWarning` machine message for the outcome.
pub(super) fn finish_landed_restore(
    config_dir: &Path,
    preserve_dir: &Path,
    old_dir: &Path,
    staging: &Path,
    skips: RestoreSkips,
) -> Value {
    let mut notes = LandedNotes::default();
    let mut messages: Vec<String> = Vec::new();
    let preserve_failed = match restore_preserved_system(config_dir, preserve_dir) {
        Ok(()) => false,
        Err(e) => {
            notes.codes.push("rollback_incomplete");
            notes.retained.push(preserve_dir.to_path_buf());
            notes
                .legacy
                .push(("preservedRetained", preserve_dir.to_path_buf()));
            messages.push(format!(
                "Restore landed but preserved credentials could not be put back: {}{}",
                e,
                retained_clause(preserve_dir)
            ));
            true
        }
    };
    let cleanup_dirs: Vec<&Path> = if preserve_failed {
        vec![staging]
    } else {
        vec![old_dir, staging]
    };
    let mut staging_legacy: Option<PathBuf> = None;
    for dir in cleanup_dirs {
        if let Err(e) = std::fs::remove_dir_all(dir) {
            // Already gone is not retention, mirroring the
            // abort cell: no code, no warning for a folder
            // that no longer exists (audit #232 L1).
            if dir.symlink_metadata().is_err() {
                continue;
            }
            notes.codes.push("staging_retained");
            notes.retained.push(dir.to_path_buf());
            if staging_legacy.is_none() && dir.symlink_metadata().is_ok() {
                staging_legacy = Some(dir.to_path_buf());
            }
            messages.push(format!(
                "Restore landed but cleanup failed: {}{}",
                e,
                retained_clause(dir)
            ));
        }
    }
    if let Some(dir) = staging_legacy {
        notes.legacy.push(("stagingRetained", dir));
    }
    if !messages.is_empty() {
        notes.warning = Some(messages.join("; "));
    }
    let best_effort = restore_best_effort_notes(config_dir);
    json!({
        "type": "oopbot_result",
        "ok": true,
        "data": best_effort.success_data(skips, notes)
    })
}

#[cfg(test)]
mod tests {
    use super::finish_landed_restore;
    use crate::interfaces::host::backups::restore_best_effort::RestoreSkips;
    use std::path::PathBuf;

    fn temp_root(label: &str) -> PathBuf {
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

    fn skips() -> RestoreSkips {
        RestoreSkips {
            credentials_skipped: vec!["system/auth.json".into()],
            ..Default::default()
        }
    }

    #[test]
    fn landed_cells_ok_coded_retained_only_existing() {
        // Clean cell: no warning, no code, folders gone.
        let root = temp_root("landed-clean");
        let (config, preserve, old, staging) = (
            root.join("config"),
            root.join("old/.system-preserve"),
            root.join("old"),
            root.join("staging"),
        );
        std::fs::create_dir_all(config.join("system")).unwrap();
        std::fs::create_dir_all(&preserve).unwrap();
        std::fs::create_dir_all(&staging).unwrap();
        let done = finish_landed_restore(&config, &preserve, &old, &staging, skips());
        assert_eq!(done["ok"], true, "{}", done);
        assert!(done["data"].get("landedWarning").is_none(), "{}", done);
        assert_eq!(done["data"]["receiptCodes"], serde_json::json!([]));
        assert_eq!(
            done["data"]["credentialsSkipped"],
            serde_json::json!(["system/auth.json"])
        );
        assert!(!old.exists() && !staging.exists());
        let _ = std::fs::remove_dir_all(&root);

        // Preserve put-back failure (preserve path is a
        // file, so reading it fails): ok WARNING data,
        // rollback_incomplete once, preserve retained,
        // old folder kept (it holds the preserve), staging
        // cleanup still attempted and succeeds.
        let root = temp_root("landed-preserve");
        let (config, old, staging) = (root.join("config"), root.join("old"), root.join("staging"));
        let preserve = old.join(".system-preserve");
        std::fs::create_dir_all(config.join("system")).unwrap();
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(&preserve, "not a folder").unwrap();
        std::fs::create_dir_all(&staging).unwrap();
        let done = finish_landed_restore(&config, &preserve, &old, &staging, skips());
        assert_eq!(done["ok"], true, "{}", done);
        assert_eq!(
            done["data"]["receiptCodes"],
            serde_json::json!(["rollback_incomplete"]),
            "{}",
            done
        );
        assert_eq!(
            done["data"]["retainedPaths"],
            serde_json::json!([preserve.to_string_lossy()])
        );
        assert_eq!(done["data"]["preservedRetained"], preserve.to_string_lossy().as_ref());
        assert!(done["data"]["landedWarning"]
            .as_str()
            .unwrap()
            .contains("could not be put back"));
        assert_eq!(
            done["data"]["credentialsSkipped"],
            serde_json::json!(["system/auth.json"])
        );
        assert!(old.exists(), "old folder holding preserve is kept");
        assert!(!staging.exists(), "staging cleanup still attempted");
        let _ = std::fs::remove_dir_all(&root);

        // Cleanup failure on the first folder (a file):
        // staging_retained once, that path retained, the
        // second folder cleanup still attempted.
        let root = temp_root("landed-cleanup");
        let (config, old, staging) = (root.join("config"), root.join("old"), root.join("staging"));
        std::fs::create_dir_all(config.join("system")).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&old, "not a folder").unwrap();
        std::fs::create_dir_all(&staging).unwrap();
        let preserve = root.join("gone-preserve");
        let done = finish_landed_restore(&config, &preserve, &old, &staging, skips());
        assert_eq!(done["ok"], true, "{}", done);
        assert_eq!(
            done["data"]["receiptCodes"],
            serde_json::json!(["staging_retained"]),
            "{}",
            done
        );
        assert_eq!(
            done["data"]["retainedPaths"],
            serde_json::json!([old.to_string_lossy()])
        );
        assert_eq!(done["data"]["stagingRetained"], old.to_string_lossy().as_ref());
        assert!(done["data"]["landedWarning"]
            .as_str()
            .unwrap()
            .contains("cleanup failed"));
        assert!(!staging.exists(), "second folder cleanup still attempted");
        let _ = std::fs::remove_dir_all(&root);

        // Both cleanup folders fail: one code, both
        // existing paths retained, legacy names the first.
        let root = temp_root("landed-cleanup-both");
        let (config, old, staging) = (root.join("config"), root.join("old"), root.join("staging"));
        std::fs::create_dir_all(config.join("system")).unwrap();
        std::fs::write(&old, "x").unwrap();
        std::fs::write(&staging, "x").unwrap();
        let preserve = root.join("gone-preserve");
        let done = finish_landed_restore(&config, &preserve, &old, &staging, skips());
        assert_eq!(
            done["data"]["receiptCodes"],
            serde_json::json!(["staging_retained"]),
            "{}",
            done
        );
        assert_eq!(
            done["data"]["retainedPaths"],
            serde_json::json!([old.to_string_lossy(), staging.to_string_lossy()])
        );
        assert_eq!(done["data"]["stagingRetained"], old.to_string_lossy().as_ref());
        let _ = std::fs::remove_dir_all(&root);

        // Cleanup folders already gone (audit #232 L1):
        // mirroring the abort cell, no code and no
        // warning for retention that does not exist.
        let root = temp_root("landed-cleanup-gone");
        let (config, old, staging) = (root.join("config"), root.join("old"), root.join("staging"));
        std::fs::create_dir_all(config.join("system")).unwrap();
        let preserve = root.join("gone-preserve");
        let done = finish_landed_restore(&config, &preserve, &old, &staging, skips());
        assert_eq!(done["ok"], true, "{}", done);
        assert_eq!(done["data"]["receiptCodes"], serde_json::json!([]), "{}", done);
        assert!(done["data"].get("landedWarning").is_none(), "{}", done);
        assert_eq!(done["data"]["retainedPaths"], serde_json::json!([]), "{}", done);
        let _ = std::fs::remove_dir_all(&root);
    }
}
