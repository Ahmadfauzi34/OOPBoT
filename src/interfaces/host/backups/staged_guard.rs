//! Seam guard staged backup/restore (Fase C seam pertama):
//! purge kredensial/link dari staged restore, strip field
//! kredensial JSON staged, dan kembalikan entri preserve
//! sesudah restore/rollback. Dipindah verbatim dari
//! backups.rs; debt batas strip/purge (formal #60) apa adanya.

use super::{is_credential_path, remove_any};
use serde_json::Value;
use std::path::Path;

/// Entri direktori yang gagal dibaca adalah Err berpath,
/// bukan dilewati `flatten()`: entri yang terlewat di purge/
/// strip bisa mendarat, dan di preserve bisa terhapus cleanup
/// sesudah `ok` palsu (Medium1 audit #211).
fn collect_entries<T>(
    dir: &Path,
    entries: impl Iterator<Item = std::io::Result<T>>,
) -> Result<Vec<T>, String> {
    entries
        .collect::<std::io::Result<Vec<T>>>()
        .map_err(|e| format!("read entry in {}: {}", dir.display(), e))
}

fn read_entries(dir: &Path) -> Result<Vec<std::fs::DirEntry>, String> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("{}: {}", dir.display(), e))?;
    collect_entries(dir, entries)
}

/// Buang dari staged restore: auth.json/.env/conflicts di
/// kedalaman berapa pun, symlink/non-reguler, dan entri link
/// arsip. Kegagalan hapus = Err (restore berhenti), bukan
/// "skipped" sambil tetap mendarat.
pub(super) fn purge_staged_credentials(
    staged_config: &Path,
    archive_links: &[String],
) -> Result<(Vec<String>, Vec<String>), String> {
    let mut credentials_skipped = Vec::new();
    let mut skipped_links: Vec<String> = archive_links.to_vec();
    for rel in archive_links {
        let path = staged_config.join(rel);
        if path.symlink_metadata().is_ok() {
            remove_any(&path)?;
        }
    }
    fn walk(
        dir: &Path,
        rel: &Path,
        credentials: &mut Vec<String>,
        links: &mut Vec<String>,
    ) -> Result<(), String> {
        for entry in read_entries(dir)? {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            let child_rel = rel.join(&name);
            let meta = path
                .symlink_metadata()
                .map_err(|e| format!("{}: {}", child_rel.display(), e))?;
            let is_link = meta.file_type().is_symlink();
            if is_credential_path(&child_rel, &entry.file_name()) || name == "conflicts" {
                remove_any(&path)?;
                credentials.push(child_rel.to_string_lossy().to_string());
            } else if is_link || (!meta.is_dir() && !meta.is_file()) {
                remove_any(&path)?;
                links.push(child_rel.to_string_lossy().to_string());
            } else if meta.is_dir() {
                walk(&path, &child_rel, credentials, links)?;
            }
        }
        Ok(())
    }
    walk(
        staged_config,
        Path::new(""),
        &mut credentials_skipped,
        &mut skipped_links,
    )?;
    credentials_skipped.sort();
    credentials_skipped.dedup();
    skipped_links.sort();
    skipped_links.dedup();
    Ok((credentials_skipped, skipped_links))
}

/// Bersihkan semua JSON config staged (root + system/**):
/// field kredensial pola-nama + URL tertanam dibuang; JSON
/// korup/non-objek di area config dihapus dan disebut.
/// Config non-JSON tidak bisa di-strip: format config lazim
/// (toml/yaml/yml/ini/conf/properties/cfg/xml) dikecualikan di
/// mana pun di luar area pengguna, dan di dalam `system/`
/// default-nya terbalik — semua non-JSON selain `.md`
/// dikecualikan dan disebut, bukan disalin verbatim
/// (formal #60, re-audit delta5: properties/cfg/xml/txt).
/// Kegagalan tulis/hapus = Err, pemanggil berhenti.
pub(super) fn strip_staged_tree(
    staged_config: &Path,
) -> Result<(Vec<String>, Vec<String>), String> {
    let mut corrupt = Vec::new();
    let mut non_json = Vec::new();
    fn walk(
        dir: &Path,
        rel: &Path,
        corrupt: &mut Vec<String>,
        non_json: &mut Vec<String>,
    ) -> Result<(), String> {
        for entry in read_entries(dir)? {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            let child_rel = rel.join(&name);
            let is_link = path
                .symlink_metadata()
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false);
            if is_link {
                continue;
            }
            if path.is_dir() {
                walk(&path, &child_rel, corrupt, non_json)?;
                continue;
            }
            // Area config mesin: semua JSON kecuali berkas
            // pengguna di workspace/memori/data.
            let user_area = child_rel.starts_with("workspace")
                || child_rel.starts_with("memori")
                || child_rel.starts_with("data");
            if user_area {
                continue;
            }
            let lower = name.to_lowercase();
            if lower.ends_with(".json") {
                if strip_staged_credentials(&path)? {
                    corrupt.push(child_rel.to_string_lossy().to_string());
                }
            } else if [
                ".toml",
                ".yaml",
                ".yml",
                ".ini",
                ".conf",
                ".properties",
                ".cfg",
                ".xml",
            ]
            .iter()
            .any(|ext| lower.ends_with(ext))
                || (child_rel.starts_with("system") && !lower.ends_with(".md"))
            {
                std::fs::remove_file(&path)
                    .map_err(|e| format!("{}: {}", path.display(), e))?;
                non_json.push(child_rel.to_string_lossy().to_string());
            }
        }
        Ok(())
    }
    walk(staged_config, Path::new(""), &mut corrupt, &mut non_json)?;
    corrupt.sort();
    non_json.sort();
    Ok((corrupt, non_json))
}

/// Satu berkas staged: `Ok(true)` = korup, sudah dihapus,
/// pemanggil menyebutnya. `Err` = gagal strip/hapus.
fn strip_staged_credentials(path: &Path) -> Result<bool, String> {
    let content = match std::fs::read(path) {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("{}: {}", path.display(), e)),
    };
    if content.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(false);
    }
    let parsed = serde_json::from_slice::<Value>(&content);
    let mut value = match parsed {
        Ok(v) if v.is_object() => v,
        _ => {
            std::fs::remove_file(path).map_err(|e| format!("{}: {}", path.display(), e))?;
            return Ok(true);
        }
    };
    let before = value.clone();
    crate::config::store::strip_credential_fields(&mut value);
    if value != before {
        crate::common::fs::write_json_atomic(path, &value, Some(0o600))
            .map_err(|e| format!("{}: {}", path.display(), e))?;
    }
    Ok(false)
}

/// Kembalikan entri preserve sesudah restore/rollback. Setiap
/// kegagalan adalah Err dan entri yang belum kembali tetap di
/// preserve_dir — pemanggil tidak menghapusnya.
pub(super) fn restore_preserved_system(config_dir: &Path, preserve_dir: &Path) -> Result<(), String> {
    let entries = match std::fs::read_dir(preserve_dir) {
        Ok(e) => collect_entries(preserve_dir, e)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{}: {}", preserve_dir.display(), e)),
    };
    let system_dir = crate::common::system_dir::effective_machine_dir(config_dir);
    std::fs::create_dir_all(&system_dir)
        .map_err(|e| format!("{}: {}", system_dir.display(), e))?;
    for entry in entries {
        let target = system_dir.join(entry.file_name());
        if target.symlink_metadata().is_ok() {
            remove_any(&target)?;
        }
        std::fs::rename(entry.path(), &target).map_err(|e| {
            format!("{} -> {}: {}", entry.path().display(), target.display(), e)
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "oopbot-staged-guard-{}-{}",
            tag,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn staged_guard_seam_purge_and_strip_characterization() {
        let staged = temp_dir("purge-strip");
        std::fs::write(staged.join("auth.json"), "{}").unwrap();
        std::fs::write(staged.join(".env"), "K=v").unwrap();
        std::fs::create_dir_all(staged.join("workspace")).unwrap();
        std::fs::write(staged.join("workspace/notes.md"), "halo").unwrap();
        std::fs::write(
            staged.join("settings.json"),
            r#"{"apiKey":"rahasia","theme":"gelap"}"#,
        )
        .unwrap();
        std::fs::write(staged.join("rusak.json"), "{bukan json").unwrap();

        let (credentials, links) =
            purge_staged_credentials(&staged, &["tautan".to_string()]).unwrap();
        assert_eq!(credentials, vec![".env", "auth.json"]);
        assert_eq!(links, vec!["tautan"]);
        assert!(!staged.join("auth.json").exists());

        let (corrupt, non_json) = strip_staged_tree(&staged).unwrap();
        assert_eq!(corrupt, vec!["rusak.json"]);
        assert!(non_json.is_empty());
        let settings = std::fs::read_to_string(staged.join("settings.json")).unwrap();
        assert!(!settings.contains("rahasia"), "{}", settings);
        assert!(settings.contains("gelap"), "{}", settings);
        assert_eq!(
            std::fs::read_to_string(staged.join("workspace/notes.md")).unwrap(),
            "halo"
        );
        let _ = std::fs::remove_dir_all(&staged);
    }

    #[test]
    fn entry_read_error_is_named_not_skipped_and_preserve_returns() {
        // Medium1 audit #211: entri gagal dibaca = Err berpath,
        // bukan ok palsu yang membiarkan cleanup menghapus auth.
        let dir = Path::new("/preserve/.system-preserve");
        let err = collect_entries(
            dir,
            [
                Ok(1),
                Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied")),
            ]
            .into_iter(),
        )
        .unwrap_err();
        assert!(err.contains("/preserve/.system-preserve"), "{}", err);
        assert!(err.contains("denied"), "{}", err);
        assert_eq!(
            collect_entries(dir, [Ok(1), Ok(2)].into_iter()).unwrap(),
            vec![1, 2]
        );

        // Sukses tetap: preserve kembali ke system/, target lama
        // diganti; preserve hilang = Ok (tidak ada yang kembali).
        let root = temp_dir("preserve-return");
        let (config, preserve) = (root.join("config"), root.join("preserve"));
        std::fs::create_dir_all(config.join("system")).unwrap();
        std::fs::create_dir_all(&preserve).unwrap();
        std::fs::write(config.join("system/auth.json"), "baru").unwrap();
        std::fs::write(preserve.join("auth.json"), "aktif").unwrap();
        restore_preserved_system(&config, &preserve).unwrap();
        assert_eq!(
            std::fs::read_to_string(config.join("system/auth.json")).unwrap(),
            "aktif"
        );
        assert!(!preserve.join("auth.json").exists());
        restore_preserved_system(&config, &root.join("tidak-ada")).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }
}
