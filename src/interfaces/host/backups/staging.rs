//! Seam staging backup/restore (Fase A PR1, pecahan backups.rs):
//! sapuan staging basi sisa crash + helper fs staging. Dipindah
//! apa adanya dari backups.rs, tanpa perubahan perilaku.

use super::backups_dir;
use std::path::Path;

pub(super) fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

/// Sapu staging backup/restore sisa crash yang sudah tua.
/// Staging berisi salinan config plaintext; tanpa sapuan ia
/// tinggal tanpa batas sesudah kill/power-loss. Ambang umur
/// menjaga staging proses lain yang sedang berjalan.
fn staging_owner_pid(name: &str, base: &str) -> Option<u32> {
    // .staging-<pid>-<seq>, .<arsip>.partial-<pid>,
    // <base>.restore-<ms>-<pid>-<seq>, <base>.old-<ms>-<pid>-<seq>
    let tail = if let Some(t) = name.strip_prefix(".staging-") {
        t.split('-').next()?
    } else if let Some(idx) = name.rfind(".partial-") {
        &name[idx + ".partial-".len()..]
    } else if let Some(t) = name
        .strip_prefix(&format!("{}.restore-", base))
        .or_else(|| name.strip_prefix(&format!("{}.old-", base)))
    {
        t.split('-').nth(1)?
    } else {
        return None;
    };
    tail.parse().ok()
}

fn process_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        Path::new(&format!("/proc/{}", pid)).exists()
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}

pub(in crate::interfaces::host) fn sweep_stale_backup_staging(config_dir: &Path) {
    sweep_stale_backup_staging_older_than(config_dir, std::time::Duration::from_secs(3600));
}

pub(in crate::interfaces::host) fn sweep_stale_backup_staging_older_than(
    config_dir: &Path,
    max_age: std::time::Duration,
) {
    let parent = config_dir.parent().unwrap_or(config_dir);
    let base = config_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("agent");
    let mut removed = 0usize;
    for dir in [backups_dir(config_dir), parent.to_path_buf()] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let is_staging = name.starts_with(".staging-")
                || (name.starts_with('.') && name.contains(".partial-"))
                || name.starts_with(&format!("{}.restore-", base))
                || name.starts_with(&format!("{}.old-", base));
            if !is_staging {
                continue;
            }
            // Pid pemilik staging tertanam di nama: proses mati
            // disapu seketika (plaintext tidak menunggu 1 jam),
            // proses hidup dipertahankan berapa pun umurnya.
            // Nama tak terparse pid jatuh ke ambang umur.
            let owner = staging_owner_pid(&name, base);
            let stale = match owner {
                Some(pid) if pid == std::process::id() => false,
                Some(pid) => !process_alive(pid),
                None => entry
                    .path()
                    .symlink_metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age >= max_age),
            };
            if stale && remove_any(&entry.path()).is_ok() {
                removed += 1;
            }
        }
    }
    if removed > 0 {
        crate::common::guard_receipt::record(format!(
            "guard: staging backup basi disapu jumlah={}",
            removed
        ));
    }
}

pub(super) fn remove_any(path: &Path) -> Result<(), String> {
    let meta = path
        .symlink_metadata()
        .map_err(|e| format!("{}: {}", path.display(), e))?;
    let res = if meta.is_dir() && !meta.file_type().is_symlink() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    res.map_err(|e| format!("{}: {}", path.display(), e))
}
