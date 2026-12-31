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

impl BestEffortNotes {
    /// Data hasil restore sukses: hitungan skip staging
    /// apa adanya, kode/retained best-effort berkode.
    pub(super) fn success_data(
        &self,
        credentials_skipped: Vec<String>,
        corrupt_config_skipped: Vec<String>,
        non_json_config_skipped: Vec<String>,
        skipped_links: Vec<String>,
    ) -> Value {
        json!({
            "credentialsSkipped": credentials_skipped,
            "corruptConfigSkipped": corrupt_config_skipped,
            "nonJsonConfigSkipped": non_json_config_skipped,
            "skippedLinks": skipped_links,
            "receiptCodes": self.codes,
            "retainedPaths": self.retained_paths,
        })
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
    use super::{collect_notes, migrate_log_lines};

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
        let data = both_failed.success_data(vec!["auth.json".into(), ".env".into()], vec![], vec![], vec![]);
        assert_eq!(data["receiptCodes"][0], "best_effort_failed");
        assert_eq!(data["credentialsSkipped"].as_array().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }
}
