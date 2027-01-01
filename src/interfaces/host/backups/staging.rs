//! Seam staging backup/restore: sapuan staging basi sisa crash
//! + helper fs. Major 1 (pilihan A): `.old-`/`.restore-` basi
//! ditahan ber-receipt bila bisa jadi salinan kredensial satu-satunya.

use super::backups_dir;
use std::path::Path;

mod hold;
mod owner;
use hold::hold_reason;
use owner::{entry_age, owner_alive, stale_decision};
pub(super) use owner::held_surface_lines;

pub(super) fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(()) }

/// Sapu staging sisa crash; ambang umur menjaga proses lain.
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

pub(in crate::interfaces::host) fn sweep_stale_backup_staging(config_dir: &Path) {
    sweep_stale_backup_staging_older_than(config_dir, std::time::Duration::from_secs(3600)) }

pub(in crate::interfaces::host) fn sweep_stale_backup_staging_older_than(
    config_dir: &Path,
    max_age: std::time::Duration,
) {
    for line in sweep_receipts(config_dir, max_age) {
        crate::common::guard_receipt::record(line);
    }
}

/// Sapuan + baris receipt: ditahan per entri (path persis,
/// ditulis lagi tiap sapuan; dedup guard.log menahan spam)
/// dan jumlah yang benar-benar disapu saja.
fn sweep_receipts(config_dir: &Path, max_age: std::time::Duration) -> Vec<String> {
    sweep_receipts_with(config_dir, max_age, &owner_alive)
}

fn sweep_receipts_with(
    config_dir: &Path,
    max_age: std::time::Duration,
    probe: &dyn Fn(u32) -> bool,
) -> Vec<String> {
    let parent = config_dir.parent().unwrap_or(config_dir);
    let base = config_dir.file_name().and_then(|s| s.to_str()).unwrap_or("agent");
    let mut removed = 0usize;
    let mut receipts = Vec::new();
    let mut held: Vec<String> = Vec::new();
    let mut enumeration_failed = false;
    for dir in [backups_dir(config_dir), parent.to_path_buf()] {
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            // Enumerasi gagal bukan "tak ada tertahan":
            // permukaan lama dipertahankan di bawah.
            Err(error) => {
                enumeration_failed = true;
                receipts.push(format!(
                    "guard: staging permukaan-retensi-gagal sebab=enumerasi path={} error={}",
                    dir.display(), error));
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    enumeration_failed = true;
                    receipts.push(format!(
                        "guard: staging permukaan-retensi-gagal sebab=enumerasi path={} error={}",
                        dir.display(), error));
                    continue;
                }
            };
            let name = entry.file_name().to_string_lossy().to_string();
            let protected = name.starts_with(&format!("{}.restore-", base))
                || name.starts_with(&format!("{}.old-", base));
            let is_staging = name.starts_with(".staging-")
                || (name.starts_with('.') && name.contains(".partial-")) || protected;
            if !is_staging { continue; }
            // Dead/reused owner swept at once; live owner kept
            // until the 24h cap. Probe runs for other pids only.
            let age = entry_age(&name, base, &entry.path());
            let pid = staging_owner_pid(&name, base);
            let alive = match pid {
                Some(p) if p != std::process::id() => probe(p),
                _ => false,
            };
            let stale = stale_decision(pid, std::process::id(), alive, age, max_age);
            if !stale { continue; }
            // Major 1: tahan ber-receipt, tanpa paksa-hapus umur.
            if protected {
                if let Some(reason) = hold_reason(&entry.path(), config_dir) {
                    held.push(format!(
                        "sebab={} path={}", reason, entry.path().display()));
                    receipts.push(format!(
                        "guard: staging ditahan sebab={} path={}",
                        reason, entry.path().display()));
                    continue;
                }
            }
            match remove_any(&entry.path()) {
                Ok(()) => removed += 1,
                // Hapus parsial dinyatakan: sisa masih ada atau
                // entri ternyata hilang walau error dilaporkan.
                Err(error) => receipts.push(format!(
                    "guard: staging gagal-hapus path={} sisa={} error={}",
                    entry.path().display(),
                    if entry.path().symlink_metadata().is_ok() { "ada" } else { "hilang" },
                    error)),
            }
        }
    }
    if removed > 0 {
        receipts.push(format!("guard: staging backup basi disapu jumlah={}", removed));
    }
    // Permukaan retensi durable di luar guard.log ber-cap
    // (kandidat #62): daftar tertahan ditulis ulang atomik
    // tiap sapuan; tak ada tertahan = berkas dihapus.
    let surface = config_dir.join("data/log/staging-hold.txt");
    // Enumerasi gagal: daftar tertahan tak terbukti lengkap,
    // permukaan lama tidak disentuh (receipt sudah di atas).
    let written: Result<(), String> = if enumeration_failed {
        Ok(())
    } else if held.is_empty() {
        match std::fs::remove_file(&surface) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    } else {
        let dir = surface.parent().unwrap();
        let tmp = dir.join(format!(".staging-hold.tmp-{}", std::process::id()));
        let attempt = std::fs::create_dir_all(dir)
            .and_then(|()| std::fs::write(&tmp, held.join("\n") + "\n"))
            .and_then(|()| set_mode(&tmp, 0o600).map_err(std::io::Error::other))
            .and_then(|()| std::fs::rename(&tmp, &surface));
        if attempt.is_err() { let _ = std::fs::remove_file(&tmp); }
        attempt.map_err(|e| e.to_string())
    };
    if let Err(error) = written {
        receipts.push(format!(
            "guard: staging permukaan-retensi-gagal path={} error={}",
            surface.display(), error));
    }
    receipts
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

#[cfg(test)]
mod tests;
