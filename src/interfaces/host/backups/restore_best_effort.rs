//! Best-effort notes after a landed restore: coded, retained only existing.

use serde_json::{json, Value};
use std::path::Path;

// Gone drops; other metadata errors keep the path named.
fn retained_exists(path: &Path) -> bool {
    match path.symlink_metadata() {
        Ok(_) => true,
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Cap a skip name list at 16; count stays whole, and a
/// truncated, duplicate, or lossy name is named, not silent.
pub(super) fn capped_names(names: &[String]) -> (Vec<String>, usize, bool) {
    let mut seen = std::collections::HashSet::new();
    let distinct: Vec<String> = names
        .iter()
        .filter(|name| seen.insert((*name).clone()))
        .cloned()
        .collect();
    let named = distinct.len() != names.len()
        || distinct.len() > 16
        || distinct.iter().any(|name| name.contains('\u{fffd}'));
    let count = distinct.len();
    (distinct.into_iter().take(16).collect(), count, named)
}

pub(super) struct BestEffortNotes {
    codes: Vec<&'static str>,
    retained_paths: Vec<String>,
}

/// Staging skip lists a landed restore reports as-is,
/// on the clean and the landed-warning cells alike.
#[derive(Default)]
pub(super) struct RestoreSkips {
    pub(super) credentials_skipped: Vec<String>,
    pub(super) corrupt_config_skipped: Vec<String>,
    pub(super) non_json_config_skipped: Vec<String>,
    pub(super) skipped_links: Vec<String>,
}

/// Landed-but-warning notes (formal #90 candidates):
/// preserve put-back / cleanup failed after the restore
/// landed, so the result stays ok with coded data. The
/// machine `warning` text rides in `landedWarning` for
/// the Android outcome only, never into the receipt;
/// legacy retained fields name a path only while it
/// still exists.
#[derive(Default)]
pub(super) struct LandedNotes {
    pub(super) codes: Vec<&'static str>,
    pub(super) retained: Vec<std::path::PathBuf>,
    pub(super) warning: Option<String>,
    pub(super) legacy: Vec<(&'static str, std::path::PathBuf)>,
}

impl BestEffortNotes {
    /// Landed restore data: staging skips as-is, landed
    /// codes/retained first, then best-effort codes and
    /// retained, each code/path once, retained only what
    /// still exists, cap 16 matching the Android receipt.
    pub(super) fn success_data(&self, skips: RestoreSkips, landed: LandedNotes) -> Value {
        let mut seen_codes = std::collections::HashSet::new();
        let codes: Vec<&str> = landed
            .codes
            .iter()
            .chain(self.codes.iter())
            .copied()
            .filter(|code| seen_codes.insert(*code))
            .collect();
        let mut seen_paths = std::collections::HashSet::new();
        let all_retained: Vec<String> = landed
            .retained
            .iter()
            .filter(|path| retained_exists(path))
            .map(|path| path.to_string_lossy().to_string())
            .chain(
                self.retained_paths
                    .iter()
                    .filter(|path| retained_exists(Path::new(path)))
                    .cloned(),
            )
            .filter(|path| seen_paths.insert(path.clone()))
            .collect();
        // Truncation is coded, never silent.
        let mut codes = codes;
        if all_retained.len() > 16 && !codes.contains(&"retained_truncated") {
            codes.push("retained_truncated");
        }
        let retained_paths: Vec<String> = all_retained.into_iter().take(16).collect();
        let (credentials, credentials_count, credentials_named) =
            capped_names(&skips.credentials_skipped);
        let (corrupt, corrupt_count, corrupt_named) = capped_names(&skips.corrupt_config_skipped);
        let (non_json, non_json_count, non_json_named) =
            capped_names(&skips.non_json_config_skipped);
        let (links, links_count, links_named) = capped_names(&skips.skipped_links);
        if corrupt_count > 0 && !codes.contains(&"corrupt_config_skipped") {
            codes.push("corrupt_config_skipped");
        }
        if (credentials_named || corrupt_named || non_json_named || links_named)
            && !codes.contains(&"codes_truncated")
        {
            codes.push("codes_truncated");
        }
        let mut data = json!({
            "credentialsSkipped": credentials,
            "credentialsSkippedCount": credentials_count,
            "corruptConfigSkipped": corrupt,
            "corruptConfigSkippedCount": corrupt_count,
            "nonJsonConfigSkipped": non_json,
            "nonJsonConfigSkippedCount": non_json_count,
            "skippedLinks": links,
            "skippedLinksCount": links_count,
            "receiptCodes": codes,
            "retainedPaths": retained_paths,
        });
        if let Some(warning) = landed.warning {
            data["restored"] = json!(true);
            data["landedWarning"] = json!(warning);
            for (field, path) in landed.legacy {
                if retained_exists(&path) {
                    data[field] = json!(path.to_string_lossy());
                }
            }
        }
        data
    }
}

/// Coded failure-result data (refresh/failed/create
/// candidate): each code exactly once, retained only paths
/// that truly still exist when recorded, deduped in order,
/// cap 16 matching the Android receipt. Fully clean means
/// empty data, not a fake code; machine error text never
/// enters the data.
pub(super) fn failure_data(codes: &[&'static str], retained: &[std::path::PathBuf]) -> Value {
    let mut seen = std::collections::HashSet::new();
    let all_retained: Vec<String> = retained
        .iter()
        .filter(|path| retained_exists(path))
        .map(|path| path.to_string_lossy().to_string())
        .filter(|path| seen.insert(path.clone()))
        .collect();
    let truncated = all_retained.len() > 16;
    let retained_paths: Vec<String> = all_retained.into_iter().take(16).collect();
    let mut seen_codes = std::collections::HashSet::new();
    let mut codes: Vec<&str> = codes
        .iter()
        .copied()
        .filter(|code| seen_codes.insert(*code))
        .collect();
    if truncated && !codes.contains(&"retained_truncated") {
        codes.push("retained_truncated");
    }
    if codes.is_empty() && retained_paths.is_empty() {
        json!({})
    } else {
        json!({ "receiptCodes": codes, "retainedPaths": retained_paths })
    }
}

pub(super) fn restore_best_effort_notes(config_dir: &Path) -> BestEffortNotes {
    let migrate = crate::common::system_dir::migrate_machine_entries(config_dir)
        .map(|outcome| outcome.errors)
        .map_err(|error| error.to_string());
    for line in migrate_log_lines(&migrate) {
        eprintln!("{line}");
    }
    let cleanup = crate::config::store::cleanup_legacy_credential_copies(config_dir)
        .map_err(|error| error);
    if let Err(error) = &cleanup {
        crate::common::guard_receipt::record(format!(
            "guard: kredensial legacy cleanup gagal sebab={}",
            error.kind()
        ));
    }
    collect_notes(
        config_dir,
        migrate,
        cleanup.map_err(|error| error.to_string()),
    )
}

/// Baris log lama kedua sel migrasi, persis wrapper
/// start-path `migrate_machine_entries_best_effort`:
/// `Ok(errors)` per error, `Err` bootstrap satu baris
/// (tak ada yang pindah, root tetap dibaca).
fn migrate_log_lines(migrate: &Result<Vec<String>, String>) -> Vec<String> {
    match migrate {
        Ok(errors) => errors
            .iter()
            .map(|error| format!("[oopbot] migrasi system/ sebagian gagal: {error}"))
            .collect(),
        Err(error) => vec![format!(
            "[oopbot] migrasi system/ gagal ({error}); entri mesin tetap dibaca dari root"
        )],
    }
}

/// Murni atas hasil dua langkah: kode tepat sekali,
/// retained hanya path yang masih ada saat dicatat
/// (bukan retensi semu), dedup urutan tetap, cap 16
/// sama dengan receipt Android.
fn collect_notes(
    config_dir: &Path,
    migrate: Result<Vec<String>, String>,
    cleanup: Result<(), String>,
) -> BestEffortNotes {
    let mut retained: Vec<String> = Vec::new();
    let mut failed = false;
    if !matches!(&migrate, Ok(errors) if errors.is_empty()) {
        failed = true;
        // Entri mesin yang belum termigrasi tetap di root
        // dan tetap dibaca dari sana; namai yang ada saja.
        for name in crate::common::machine_home::MACHINE_ENTRIES {
            let path = config_dir.join(name);
            if retained_exists(&path) {
                retained.push(path.to_string_lossy().to_string());
            }
        }
    }
    if cleanup.is_err() {
        failed = true;
        // Berkas models yang mungkin masih membawa salinan
        // legacy; yang tidak ada tidak diklaim tertahan.
        let models = [
            crate::common::system_dir::machine_write_path(config_dir, "models.json"),
            config_dir.join("models.json"),
        ];
        for path in models {
            if path.is_file() {
                retained.push(path.to_string_lossy().to_string());
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    retained.retain(|path| seen.insert(path.clone()));
    retained.truncate(16);
    BestEffortNotes {
        codes: if failed {
            vec!["best_effort_failed"]
        } else {
            Vec::new()
        },
        retained_paths: retained,
    }
}

#[cfg(test)]
mod tests;
