//! Seam tar backup/restore (Fase A PR3): baca manifest +
//! daftar entri arsip, validasi path entri, deteksi entri
//! link, dan escape pola --exclude. Pindahan apa adanya dari
//! backups.rs tanpa perubahan perilaku; perbaikan fail-closed
//! parse tar (Major 2 Lina) PR terpisah sesudah seam ini.

use super::{
    BACKUP_CREDENTIAL_EXCLUDED, BACKUP_EXCLUDED, BACKUP_FORMAT,
    BACKUP_SYSTEM_EXCLUDED, BACKUP_VERSION,
};
use serde_json::Value;
use std::path::Path;

pub(in crate::interfaces::host) fn read_backup_manifest_from_tar(
    archive: &Path,
) -> Result<(Value, Vec<String>), (&'static str, &'static str, String)> {
    let list_out = std::process::Command::new("tar")
        .arg("-tzf")
        .arg(archive)
        .output()
        .map_err(|e| {
            (
                "bad_backup",
                "backup_unreadable",
                format!("tar failed: {}", e),
            )
        })?;
    if !list_out.status.success() {
        return Err((
            "bad_backup",
            "backup_damaged",
            format!(
                "The backup is damaged: {}",
                String::from_utf8_lossy(&list_out.stderr).trim()
            ),
        ));
    }
    let raw_list = String::from_utf8_lossy(&list_out.stdout);
    let entries: Vec<String> = raw_list
        .lines()
        .map(|l| l.trim().trim_start_matches("./").to_string())
        .filter(|l| !l.is_empty())
        .collect();
    if entries.is_empty() {
        return Err((
            "not_backup",
            "archive_empty",
            "The archive is empty".to_string(),
        ));
    }
    let first_raw = raw_list.lines().next().unwrap_or("").trim();
    if entries[0] != "manifest.json" {
        return Err((
            "not_backup",
            "backup_not_oopbot",
            "This file is not an OOPBoT configuration backup".to_string(),
        ));
    }

    let manifest_out = std::process::Command::new("tar")
        .arg("-xOzf")
        .arg(archive)
        .arg(first_raw)
        .output()
        .map_err(|e| {
            (
                "bad_backup",
                "backup_unreadable",
                format!("tar read failed: {}", e),
            )
        })?;
    if !manifest_out.status.success() {
        return Err((
            "not_backup",
            "backup_not_oopbot",
            "This file is not an OOPBoT configuration backup".to_string(),
        ));
    }
    let parsed: Value = serde_json::from_slice(&manifest_out.stdout).map_err(|_| {
        (
            "not_backup",
            "backup_not_oopbot",
            "This file is not an OOPBoT configuration backup".to_string(),
        )
    })?;
    if parsed.get("format").and_then(|v| v.as_str()) != Some(BACKUP_FORMAT) {
        return Err((
            "not_backup",
            "backup_not_oopbot",
            "This file is not an OOPBoT configuration backup".to_string(),
        ));
    }
    if parsed.get("version").and_then(|v| v.as_u64()) != Some(BACKUP_VERSION) {
        return Err((
            "backup_version",
            "backup_from_newer_oopbot",
            "This backup is from a newer OOPBoT; update OOPBoT to restore it".to_string(),
        ));
    }
    Ok((parsed, entries))
}

pub(in crate::interfaces::host) fn validate_backup_entries(
    entries: &[String],
) -> Result<(), (&'static str, &'static str, String)> {
    let mut seen_paths = std::collections::HashSet::new();
    for raw_entry in entries.iter().skip(1) {
        let trimmed = raw_entry.trim_end_matches('/');
        if trimmed.is_empty() || trimmed == "config" {
            continue;
        }
        if !trimmed.starts_with("config/") {
            return Err((
                "bad_backup",
                "backup_path_outside_config",
                format!(
                    "The backup holds a file outside the configuration: {}",
                    trimmed
                ),
            ));
        }
        let rel = &trimmed["config/".len()..];
        let segs: Vec<&str> = rel.split('/').collect();
        if segs
            .iter()
            .any(|s| s.is_empty() || *s == "." || *s == ".." || s.contains('\0'))
        {
            return Err((
                "bad_backup",
                "backup_path_unsafe",
                format!("The backup holds an unsafe path: {}", trimmed),
            ));
        }
        if let Some(first) = segs.first() {
            if BACKUP_EXCLUDED.contains(first) {
                return Err((
                    "bad_backup",
                    "backup_holds_excluded",
                    format!("The backup holds {}, which a restore never replaces", first),
                ));
            }
            if *first == "system" {
                if let Some(second) = segs.get(1) {
                    // Credential entries in an old backup are allowed
                    // through validation and skipped at restore time
                    // (never landed), not rejected wholesale.
                    if BACKUP_SYSTEM_EXCLUDED.contains(second)
                        && !BACKUP_CREDENTIAL_EXCLUDED.contains(second)
                        && *second != "conflicts"
                    {
                        return Err((
                            "bad_backup",
                            "backup_holds_excluded",
                            format!(
                                "The backup holds system/{}, which a restore never replaces",
                                second
                            ),
                        ));
                    }
                }
            }
        }
        if !seen_paths.insert(rel.to_string()) {
            return Err((
                "bad_backup",
                "backup_path_twice",
                format!("The backup holds {} twice", rel),
            ));
        }
    }
    Ok(())
}

pub(super) fn tar_exclude_escape(rel: &str) -> String {
    // Pola --exclude adalah glob fnmatch: nama berisi [ ] * ?
    // tidak boleh mengubah arti pola pengecualian link.
    let mut out = String::with_capacity(rel.len());
    for c in rel.chars() {
        if matches!(c, '[' | ']' | '*' | '?' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Entri link (symlink/hardlink) di arsip, dari `tar -tvzf`.
/// Hardlink hasil ekstrak tampak berkas biasa, jadi daftar ini
/// satu-satunya cara mengenalinya sebelum mendarat. Deteksi
/// gagal = Err dan restore berhenti (fail-closed, Major Lina):
/// daftar kosong karena tar gagal bukan bukti tanpa link.
pub(in crate::interfaces::host) fn tar_link_entries(archive: &Path) -> Result<Vec<String>, String> {
    let out = std::process::Command::new("tar")
        .arg("-tvzf")
        .arg(archive)
        .output()
        .map_err(|e| format!("tar failed: {}", e))?;
    if !out.status.success() {
        return Err(format!(
            "tar listing failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let mut links = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let kind = line.chars().next().unwrap_or('-');
        if kind != 'l' && kind != 'h' {
            continue;
        }
        // mode owner size YYYY-MM-DD HH:MM name [-> target|link to target]
        let parts: Vec<&str> = line.split_whitespace().collect();
        let name_owned = parts.get(5..).map(|p| p.join(" ")).unwrap_or_default();
        let name = name_owned.trim();
        if name.is_empty() {
            return Err(format!("unparseable link entry: {}", line));
        }
        let (name, target) = match name.split_once(" link to ") {
            Some((n, t)) => (n, Some(t)),
            None => (name.split(" -> ").next().unwrap_or(name), None),
        };
        let mut recognized = false;
        for candidate in [Some(name), target].into_iter().flatten() {
            let candidate = candidate.trim().trim_start_matches("./");
            if let Some(rel) = candidate.strip_prefix("config/") {
                links.push(rel.to_string());
                recognized = true;
            }
        }
        if !recognized {
            return Err(format!("link entry outside config/: {}", line));
        }
    }
    Ok(links)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    // Karakterisasi seam tar_guard (Fase A PR3): perilaku yang
    // sama sebelum/sesudah pindah dari backups.rs, termasuk
    // batas fail-open parse tar yang belum diperbaiki di PR ini.
    #[test]
    fn validate_entries_characterization() {
        assert!(validate_backup_entries(&entries(&[
            "manifest.json",
            "config/",
            "config/settings.json",
            "config/system/models.json",
            "config/system/auth.json",
        ]))
        .is_ok());
        for bad in [
            vec!["manifest.json", "lain.txt"],
            vec!["manifest.json", "config/../keluar"],
            vec!["manifest.json", "config//ganda"],
            vec!["manifest.json", "config/sessions/x"],
            vec!["manifest.json", "config/system/conflicts/x"],
            vec!["manifest.json", "config/a", "config/a"],
        ] {
            // conflicts di system/ lolos validasi (dipurga saat
            // restore); sisanya ditolak.
            let ok = validate_backup_entries(&entries(&bad)).is_ok();
            assert_eq!(ok, bad[1].contains("conflicts"), "{bad:?}");
        }
    }

    #[test]
    fn exclude_escape_characterization() {
        assert_eq!(tar_exclude_escape("biasa/link"), "biasa/link");
        assert_eq!(tar_exclude_escape("[x]"), "\\[x\\]");
        assert_eq!(tar_exclude_escape("star*"), "star\\*");
        assert_eq!(tar_exclude_escape("q?"), "q\\?");
        assert_eq!(tar_exclude_escape("a\\b"), "a\\\\b");
        // Spasi tidak di-escape: pola exclude nama satu-spasi
        // tetap mengenai entrinya (kontrol negatif C2).
        assert_eq!(tar_exclude_escape("my link"), "my link");
    }

    #[test]
    fn manifest_and_link_entries_characterization() {
        let root = std::env::temp_dir().join(format!(
            "oopbot_tar_guard_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let stage = root.join("stage");
        std::fs::create_dir_all(stage.join("config")).unwrap();
        std::fs::write(
            stage.join("manifest.json"),
            format!(
                "{{\"format\":\"{}\",\"version\":{}}}",
                BACKUP_FORMAT, BACKUP_VERSION
            ),
        )
        .unwrap();
        std::fs::write(stage.join("config/settings.json"), "{}").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc", stage.join("config/tautan")).unwrap();
        let archive = root.join("backup.tar.gz");
        let status = std::process::Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(&stage)
            .arg("manifest.json")
            .arg("config")
            .status()
            .unwrap();
        assert!(status.success());
        let (manifest, listed) = read_backup_manifest_from_tar(&archive).unwrap();
        assert_eq!(manifest["format"], BACKUP_FORMAT);
        assert!(listed.iter().any(|e| e == "config/settings.json"));
        assert!(validate_backup_entries(&listed).is_ok());
        #[cfg(unix)]
        assert_eq!(
            tar_link_entries(&archive).unwrap(),
            vec!["tautan".to_string()]
        );
        // Arsip bukan OOPBoT dan arsip hilang ditolak jujur.
        let asing = root.join("asing.tar.gz");
        std::fs::write(stage.join("manifest.json"), "{}").unwrap();
        assert!(std::process::Command::new("tar")
            .arg("-czf")
            .arg(&asing)
            .arg("-C")
            .arg(&stage)
            .arg("manifest.json")
            .status()
            .unwrap()
            .success());
        assert!(read_backup_manifest_from_tar(&asing).is_err());
        assert!(tar_link_entries(&root.join("tidak-ada.tar.gz")).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
