//! Seam stamp/copy Fase C: stempel nama arsip dan salin
//! pohon config ke staging backup, dipindah verbatim dari
//! backups.rs (nol perilaku). Langkah kedua create;
//! create.rs tidak ditambahi copy agar tidak melewati 350.

use super::staging::set_mode;
use super::{
    is_credential_file_name, BACKUP_CREDENTIAL_EXCLUDED, BACKUP_EXCLUDED, BACKUP_SYSTEM_EXCLUDED,
};
use crate::common::time::{civil_from_days, epoch_ms};
use std::path::Path;

pub(in crate::interfaces::host) fn compact_iso_stamp() -> String {
    let ms = epoch_ms();
    let secs = ms / 1000;
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let hours = rem / 3600;
    let minutes = (rem % 3600) / 60;
    let seconds = rem % 60;
    let (year, month, day) = civil_from_days(days as i64);
    format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
        year, month, day, hours, minutes, seconds
    )
}

#[derive(Default)]
pub(in crate::interfaces::host) struct CopyState {
    pub(in crate::interfaces::host) count: usize,
    pub(in crate::interfaces::host) skipped_links: Vec<String>,
    pub(in crate::interfaces::host) skipped_credentials: Vec<String>,
}

pub(in crate::interfaces::host) fn copy_config_tree(
    src_dir: &Path,
    dst_dir: &Path,
    rel_dir: &Path,
    depth: usize,
    state: &mut CopyState,
    progress_cb: &mut dyn FnMut(&str, &str, usize),
) -> Result<(), String> {
    std::fs::create_dir_all(dst_dir).map_err(|e| e.to_string())?;
    set_mode(dst_dir, 0o700)?;
    let entries = std::fs::read_dir(src_dir).map_err(|e| e.to_string())?;
    let mut items: Vec<_> = entries.flatten().collect();
    items.sort_by_key(|e| e.file_name());
    for entry in items {
        let name = entry.file_name().to_string_lossy().to_string();
        if depth == 0
            && (BACKUP_EXCLUDED.contains(&name.as_str())
                || BACKUP_CREDENTIAL_EXCLUDED.contains(&name.as_str()))
        {
            continue;
        }
        if depth == 1
            && src_dir.file_name().is_some_and(|n| n == "system")
            && BACKUP_SYSTEM_EXCLUDED.contains(&name.as_str())
        {
            continue;
        }
        // Kredensial dan karantina dikecualikan di kedalaman
        // berapa pun: conflicts/ akar maupun bersarang berisi
        // config korup yang mungkin memuat kunci plaintext.
        let child_rel = rel_dir.join(&name);
        if is_credential_file_name(&name) || name == "conflicts" {
            state.skipped_credentials.push(child_rel.to_string_lossy().to_string());
            continue;
        }
        let src_path = entry.path();
        let dst_path = dst_dir.join(&name);
        let Ok(meta) = std::fs::symlink_metadata(&src_path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            // Symlink tidak pernah disalin: targetnya bisa berkas
            // kredensial di luar pohon config.
            state.skipped_links.push(child_rel.to_string_lossy().to_string());
        } else if meta.is_dir() {
            state.count += 1;
            if state.count == 1 || state.count.is_multiple_of(25) {
                let verb_noun = if state.count == 1 { "item" } else { "items" };
                progress_cb(
                    &format!("Backed up {} {}", state.count, verb_noun),
                    "backup_progress_backed_up",
                    state.count,
                );
            }
            copy_config_tree(
                &src_path,
                &dst_path,
                &child_rel,
                depth + 1,
                state,
                progress_cb,
            )?;
        } else if meta.is_file() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() > 1 {
                    // Hardlink bisa menunjuk berkas kredensial di
                    // luar pohon; isinya tidak disalin.
                    state.skipped_links.push(child_rel.to_string_lossy().to_string());
                    continue;
                }
            }
            std::fs::copy(&src_path, &dst_path).map_err(|e| e.to_string())?;
            set_mode(&dst_path, 0o600)?;
            state.count += 1;
            if state.count == 1 || state.count.is_multiple_of(25) {
                let verb_noun = if state.count == 1 { "item" } else { "items" };
                progress_cb(
                    &format!("Backed up {} {}", state.count, verb_noun),
                    "backup_progress_backed_up",
                    state.count,
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{compact_iso_stamp, copy_config_tree, CopyState};
    use std::path::Path;

    #[test]
    fn copy_seam_excludes_and_names_skips() {
        let stamp = compact_iso_stamp();
        assert_eq!(stamp.len(), 16, "{stamp}");
        assert_eq!(&stamp[8..9], "T", "{stamp}");
        assert!(stamp.ends_with('Z'), "{stamp}");

        let root = std::env::temp_dir().join(format!(
            "oopbot-copy-seam-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let config = root.join("config");
        let dst = root.join("staging");
        for dir in ["sessions", "system/sessions", "workspace/conflicts"] {
            std::fs::create_dir_all(config.join(dir)).unwrap();
        }
        std::fs::write(config.join("sessions/s.json"), "sesi").unwrap();
        std::fs::write(config.join("system/sessions/s.json"), "sesi").unwrap();
        std::fs::write(config.join("system/auth.json"), "{}").unwrap();
        std::fs::write(config.join("workspace/.env"), "K=v\n").unwrap();
        std::fs::write(config.join("workspace/conflicts/z.json"), "{}").unwrap();
        std::fs::write(config.join("workspace/catatan.txt"), "isi pengguna").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            config.join("workspace/catatan.txt"),
            config.join("workspace/tautan"),
        )
        .unwrap();

        let mut state = CopyState::default();
        copy_config_tree(&config, &dst, Path::new(""), 0, &mut state, &mut |_, _, _| {}).unwrap();
        assert_eq!(
            std::fs::read_to_string(dst.join("workspace/catatan.txt")).unwrap(),
            "isi pengguna"
        );
        assert!(!dst.join("sessions").exists());
        assert!(!dst.join("system/sessions").exists());
        assert!(!dst.join("system/auth.json").exists());
        assert!(!dst.join("workspace/.env").exists());
        assert!(!dst.join("workspace/conflicts").exists());
        assert!(
            state.skipped_credentials.iter().any(|s| s == "workspace/.env"),
            "{:?}",
            state.skipped_credentials
        );
        assert!(
            state
                .skipped_credentials
                .iter()
                .any(|s| s == "workspace/conflicts"),
            "{:?}",
            state.skipped_credentials
        );
        #[cfg(unix)]
        {
            assert!(!dst.join("workspace/tautan").exists());
            assert!(
                state.skipped_links.iter().any(|s| s == "workspace/tautan"),
                "{:?}",
                state.skipped_links
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
