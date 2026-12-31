//! Best-effort sesudah restore sukses: migrasi entri
//! mesin + cleanup salinan kredensial legacy. Gagalnya
//! tidak membatalkan restore yang sudah mendarat, tapi
//! tidak senyap lagi (kandidat formal #72): kode
//! `best_effort_failed` + path tertahan yang benar-benar
//! masih ada masuk data hasil untuk receipt Android.
//! Teks error mesin tidak diteruskan; log/guard-receipt
//! jalur best-effort lama tetap ditulis di sini.

use serde_json::{json, Value};
use std::path::Path;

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
            .filter(|path| path.symlink_metadata().is_ok())
            .map(|path| path.to_string_lossy().to_string())
            .chain(self.retained_paths.iter().cloned())
            .filter(|path| seen_paths.insert(path.clone()))
            .collect();
        // Truncation is coded, never silent.
        let mut codes = codes;
        if all_retained.len() > 16 && !codes.contains(&"retained_truncated") {
            codes.push("retained_truncated");
        }
        let retained_paths: Vec<String> = all_retained.into_iter().take(16).collect();
        let mut data = json!({
            "credentialsSkipped": skips.credentials_skipped,
            "corruptConfigSkipped": skips.corrupt_config_skipped,
            "nonJsonConfigSkipped": skips.non_json_config_skipped,
            "skippedLinks": skips.skipped_links,
            "receiptCodes": codes,
            "retainedPaths": retained_paths,
        });
        if let Some(warning) = landed.warning {
            data["restored"] = json!(true);
            data["landedWarning"] = json!(warning);
            for (field, path) in landed.legacy {
                if path.symlink_metadata().is_ok() {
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
        .filter(|path| path.symlink_metadata().is_ok())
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
            if path.symlink_metadata().is_ok() {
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
mod tests {
    use super::{collect_notes, failure_data, migrate_log_lines, LandedNotes, RestoreSkips};

    #[test]
    fn migrate_log_lines_both_cells() {
        assert!(migrate_log_lines(&Ok(Vec::new())).is_empty());
        assert_eq!(
            migrate_log_lines(&Ok(vec!["satu".into(), "dua".into()])),
            [
                "[oopbot] migrasi system/ sebagian gagal: satu",
                "[oopbot] migrasi system/ sebagian gagal: dua",
            ]
        );
        assert_eq!(
            migrate_log_lines(&Err("probe".into())),
            ["[oopbot] migrasi system/ gagal (probe); entri mesin tetap dibaca dari root"]
        );
    }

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
    fn best_effort_notes_code_once_retained_only_existing() {
        let root = temp_root("best-effort-notes");
        let config = root.join("config");
        std::fs::create_dir_all(config.join("system")).unwrap();
        std::fs::write(config.join("auth.json"), "{}").unwrap();
        std::fs::write(config.join("system/models.json"), "{}").unwrap();

        let ok = collect_notes(&config, Ok(Vec::new()), Ok(()));
        assert!(ok.codes.is_empty() && ok.retained_paths.is_empty());

        let migrate_failed = collect_notes(&config, Err("probe".into()), Ok(()));
        assert_eq!(migrate_failed.codes, ["best_effort_failed"]);
        assert_eq!(
            migrate_failed.retained_paths,
            [config.join("auth.json").to_string_lossy().to_string()]
        );

        let both_failed = collect_notes(
            &config,
            Ok(vec!["satu entri gagal".into()]),
            Err("cleanup".into()),
        );
        assert_eq!(both_failed.codes, ["best_effort_failed"]);
        assert_eq!(
            both_failed.retained_paths,
            [
                config.join("auth.json").to_string_lossy().to_string(),
                config
                    .join("system/models.json")
                    .to_string_lossy()
                    .to_string()
            ]
        );
        let skips = RestoreSkips {
            credentials_skipped: vec!["auth.json".into(), ".env".into()],
            ..Default::default()
        };
        let data = both_failed.success_data(skips, LandedNotes::default());
        assert_eq!(data["receiptCodes"][0], "best_effort_failed");
        assert_eq!(data["credentialsSkipped"].as_array().unwrap().len(), 2);
        assert!(data.get("landedWarning").is_none());
        // Landed warning merges ahead of best-effort: codes
        // once, retained only existing, legacy only existing,
        // skip count preserved (formal #90 candidates).
        let kept = root.join("kept");
        std::fs::write(&kept, "x").unwrap();
        let landed = LandedNotes {
            codes: vec!["staging_retained", "staging_retained"],
            retained: vec![kept.clone(), root.join("gone")],
            warning: Some("Restore landed but cleanup failed".into()),
            legacy: vec![
                ("stagingRetained", kept.clone()),
                ("preservedRetained", root.join("gone")),
            ],
        };
        let skips = RestoreSkips {
            credentials_skipped: vec!["auth.json".into()],
            ..Default::default()
        };
        let data = both_failed.success_data(skips, landed);
        assert_eq!(
            data["receiptCodes"],
            serde_json::json!(["staging_retained", "best_effort_failed"])
        );
        assert_eq!(data["retainedPaths"][0], kept.to_string_lossy().as_ref());
        assert_eq!(data["stagingRetained"], kept.to_string_lossy().as_ref());
        assert!(data.get("preservedRetained").is_none());
        assert_eq!(data["restored"], true);
        assert_eq!(data["landedWarning"], "Restore landed but cleanup failed");
        assert_eq!(data["credentialsSkipped"], serde_json::json!(["auth.json"]));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn failure_data_code_once_retained_only_existing() {
        let root = temp_root("failure-data");
        std::fs::create_dir_all(&root).unwrap();
        let kept = root.join("kept");
        std::fs::write(&kept, "x").unwrap();
        let data = failure_data(
            &["rollback_incomplete", "rollback_incomplete"],
            &[kept.clone(), kept.clone(), root.join("gone")],
        );
        assert_eq!(data["receiptCodes"], serde_json::json!(["rollback_incomplete"]));
        assert_eq!(
            data["retainedPaths"],
            serde_json::json!([kept.to_string_lossy()])
        );
        assert_eq!(failure_data(&[], &[root.join("gone")]), serde_json::json!({}));
        // 17 existing paths truncate coded; exactly 16 does not.
        let many: Vec<_> = (0..17)
            .map(|i| {
                let path = root.join(format!("many-{i}"));
                std::fs::write(&path, "x").unwrap();
                path
            })
            .collect();
        let capped = failure_data(&[], &many);
        assert_eq!(capped["retainedPaths"].as_array().unwrap().len(), 16);
        assert_eq!(capped["receiptCodes"], serde_json::json!(["retained_truncated"]));
        let exact = failure_data(&[], &many[..16]);
        assert_eq!(exact["receiptCodes"], serde_json::json!([]), "{}", exact);
        let _ = std::fs::remove_dir_all(&root);
    }
}
