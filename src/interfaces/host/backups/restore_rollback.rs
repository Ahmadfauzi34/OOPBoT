//! Restore rollback: failures collected with paths, coded
//! into the receipt, retained only what still exists. Its
//! own seam so restore.rs stays under the size gate
//! (LOC boundary).

use super::restore_best_effort::failure_data;
use super::restore_stage::restore_abort_coded;
use serde_json::{json, Value};
use std::path::Path;


// Rollback must not be silent: failures are collected
// with paths (never contents) and appended to the
// original error.
pub(super) fn note_rollback(
    failures: &mut Vec<String>,
    retained: &mut Vec<std::path::PathBuf>,
    what: String,
    candidate: std::path::PathBuf,
    result: std::io::Result<()>,
    allow_not_found: bool,
) {
    if let Err(e) = result {
        if !(allow_not_found && e.kind() == std::io::ErrorKind::NotFound) {
            failures.push(format!("{}: {}", what, e));
            retained.push(candidate);
        }
    }
}

pub(super) fn rollback_note(failures: Vec<String>) -> String {
    if failures.is_empty() {
        String::new()
    } else {
        format!("; rollback incomplete, retained: {}", failures.join("; "))
    }
}

pub(super) fn rollback_moved(
    old_dir: &Path,
    config_dir: &Path,
    names: &[String],
) -> (Vec<String>, Vec<std::path::PathBuf>) {
    let (mut failures, mut retained) = (Vec::new(), Vec::new());
    for name in names {
        let from = old_dir.join(name);
        let to = config_dir.join(name);
        note_rollback(
            &mut failures,
            &mut retained,
            format!("{} -> {}", from.display(), to.display()),
            from.clone(),
            std::fs::rename(&from, &to),
            false,
        );
    }
    (failures, retained)
}

pub(super) fn rollback_landed(
    config_dir: &Path,
    names: &[String],
) -> (Vec<String>, Vec<std::path::PathBuf>) {
    let (mut failures, mut retained) = (Vec::new(), Vec::new());
    for name in names {
        let path = config_dir.join(name);
        let result = match path.symlink_metadata() {
            Ok(md) if md.is_dir() && !md.file_type().is_symlink() => {
                std::fs::remove_dir_all(&path)
            }
            Ok(_) => std::fs::remove_file(&path),
            Err(e) => Err(e),
        };
        note_rollback(
            &mut failures,
            &mut retained,
            path.display().to_string(),
            path.clone(),
            result,
            true,
        );
    }
    (failures, retained)
}

pub(super) fn rollback_abort(
    staging: &Path,
    msg: &str,
    not_started: bool,
    preserve_dir: &Path,
    rollback: Result<(), String>,
    failures: Vec<String>,
    mut retained: Vec<std::path::PathBuf>,
) -> Value {
    let incomplete = rollback.is_err() || !failures.is_empty();
    if rollback.is_err() {
        retained.push(preserve_dir.to_path_buf());
    }
    restore_abort_coded(
        staging,
        "io_error",
        format!(
            "Failed to {} (restore {}){}{}",
            msg,
            if not_started { "not started" } else { "rolled back" },
            rollback
                .err()
                .map(|e| format!("; preserved entries retained in {}: {}", preserve_dir.display(), e))
                .unwrap_or_default(),
            rollback_note(failures)
        ),
        if incomplete {
            &["rollback_incomplete"]
        } else {
            &[]
        },
        &retained,
    )
}

/// Failure data after landing: legacy fields kept,
/// receipt codes/retained added from the same seam.
pub(super) fn landed_failure_data(field: &str, retained: &Path, code: &'static str) -> Value {
    let mut data = failure_data(&[code], &[retained.to_path_buf()]);
    data["restored"] = json!(true);
    data[field] = json!(retained.to_string_lossy());
    data
}

#[cfg(test)]
mod tests {
    use super::{rollback_landed, rollback_moved, rollback_note};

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
    fn rollback_failures_name_retained_paths_notfound_rules() {
        let root = temp_root("rollback-note");
        let (old, config) = (root.join("old"), root.join("config"));
        std::fs::create_dir_all(config.join("blocked")).unwrap();
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(config.join("blocked/child.txt"), "x").unwrap();
        std::fs::write(old.join("blocked"), "old").unwrap();
        let names = vec!["blocked".to_string(), "gone".to_string()];
        let (failures, retained) = rollback_moved(&old, &config, &names);
        assert_eq!(failures.len(), 2, "{:?}", failures);
        assert!(failures[0].contains(&old.join("blocked").display().to_string()));
        assert!(failures[1].contains("gone"));
        assert_eq!(retained, [old.join("blocked"), old.join("gone")]);
        assert!(rollback_note(failures).starts_with("; rollback incomplete, retained: "));
        assert_eq!(rollback_note(Vec::new()), "");
        // Removing landed: already-gone is silent, an impossible path speaks.
        assert!(rollback_landed(&config, &["already-gone".to_string()]).0.is_empty());
        let not_dir = root.join("file");
        std::fs::write(&not_dir, "x").unwrap();
        let (failures, _) = rollback_landed(&not_dir, &["x".to_string()]);
        assert_eq!(failures.len(), 1);
        assert!(failures[0].contains(&not_dir.join("x").display().to_string()));
        let _ = std::fs::remove_dir_all(&root);
    }
}
