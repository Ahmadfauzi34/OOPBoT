//! Seam staging backup/restore: sapuan staging basi sisa crash
//! + helper fs. Major 1 (pilihan A): `.old-`/`.restore-` basi
//! ditahan ber-receipt bila bisa jadi salinan kredensial satu-satunya.

use super::backups_dir;
use std::path::Path;

mod hold;
mod owner;
use hold::hold_reason;
use owner::{entry_age, owner_alive};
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
    let parent = config_dir.parent().unwrap_or(config_dir);
    let base = config_dir.file_name().and_then(|s| s.to_str()).unwrap_or("agent");
    let mut removed = 0usize;
    let mut receipts = Vec::new();
    let mut held: Vec<String> = Vec::new();
    for dir in [backups_dir(config_dir), parent.to_path_buf()] {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let protected = name.starts_with(&format!("{}.restore-", base))
                || name.starts_with(&format!("{}.old-", base));
            let is_staging = name.starts_with(".staging-")
                || (name.starts_with('.') && name.contains(".partial-")) || protected;
            if !is_staging { continue; }
            // Pid pemilik tertanam di nama: pemilik mati/pid
            // dipakai ulang proses bukan-oopbot disapu seketika
            // (plaintext tidak menunggu 1 jam). Pemilik hidup
            // dipertahankan, tapi cap keras 24 jam tetap menyapu
            // (pid dipakai ulang oopbot lain / non-unix / operasi
            // ditinggal proses panjang); `.old-`/`.restore-` yang
            // masih salinan satu-satunya tetap ditahan di bawah.
            // Nama tak terparse pid jatuh ke ambang umur.
            let age = entry_age(&name, base, &entry.path());
            let over_cap = age.is_some_and(|a| a >= std::time::Duration::from_secs(24 * 3600));
            let stale = match staging_owner_pid(&name, base) {
                Some(pid) if pid == std::process::id() => over_cap,
                Some(pid) => !owner_alive(pid) || over_cap,
                None => age.is_some_and(|a| a >= max_age),
            };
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
    let written: Result<(), String> = if held.is_empty() {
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
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn root(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "oopbot_staging_hold_{}_{}_{}", name, std::process::id(), nanos));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".oopbot")).unwrap();
        dir
    }

    fn write(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap(); }

    fn sweep(config: &Path) -> Vec<String> {
        sweep_receipts(config, std::time::Duration::from_secs(3600)) }

    #[test]
    fn sole_auth_held_exact_path_then_healthy_active_sweeps() {
        let root = root("sole");
        let config = root.join(".oopbot");
        let old = root.join(".oopbot.old-1-2147483647-3");
        write(&old.join("system/auth.json"), "{\"g\":{\"apiKey\":\"k\"}}");
        let receipts = sweep(&config);
        assert!(old.exists());
        assert_eq!(receipts, vec![format!(
            "guard: staging ditahan sebab=salinan-kredensial-satu-satunya path={}",
            old.display())]);
        assert_eq!(sweep(&config), receipts, "sapuan ulang menulis lagi");
        write(&config.join("system/auth.json"), "{corrupt");
        assert!(sweep(&config)[0].contains("sebab=padanan-aktif-korup"));
        write(&config.join("system/auth.json"),
              "{\"g\":{\"scannedKeyFingerprint\":\"abc\"}}" );
        assert!(sweep(&config)[0].contains("salinan-kredensial-satu-satunya"));
        assert!(old.exists());
        write(&config.join("system/auth.json"), "{\"g\":{\"apiKey\":\"baru\"}}");
        assert_eq!(sweep(&config),
                   vec!["guard: staging backup basi disapu jumlah=1"]);
        assert!(!old.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_models_env_held_staging_shapes_and_clean_old_swept() {
        let root = root("shapes");
        let config = root.join(".oopbot");
        let held = [
            root.join(".oopbot.restore-1-2147483647-3"),
            root.join(".oopbot.old-2-2147483647-3"),
            root.join(".oopbot.old-3-2147483647-3"),
        ];
        write(&held[0].join("system/auth.json"), "{\"g\":{\"apiKey\":\"k\"}}");
        write(&held[1].join("models.json"),
              "{\"providers\":{\"g\":{\"apiKey\":\"legacy\"}}}");
        write(&held[2].join("system/.env"), "GEMINI_API_KEY=k\n");
        // Aktif hanya komentar + nilai kosong berkomentar:
        // bukan sehat, old .env tetap tertahan (M1).
        write(&config.join("system/.env"),
              "#GEMINI_API_KEY=k\nGEMINI_API_KEY= # lama\n");
        let swept = [
            root.join(".staging-2147483647-1"),
            root.join(".x.tar.gz.partial-2147483647"),
            root.join(".oopbot.old-4-2147483647-3"),
            root.join(".oopbot.old-5-2147483647-3"), // berkas, bukan dir
        ];
        write(&swept[0].join("system/auth.json"), "{\"g\":{\"apiKey\":\"k\"}}");
        write(&swept[1].join("auth.json"), "{\"g\":{\"apiKey\":\"k\"}}");
        write(&swept[2].join("system/settings.json"), "{}");
        write(&swept[3], "bukan direktori");
        let receipts = sweep(&config);
        assert!(held.iter().all(|p| p.exists()));
        assert!(swept.iter().all(|p| !p.exists()));
        assert!(receipts.contains(
            &"guard: staging backup basi disapu jumlah=4".to_string()));
        assert_eq!(receipts.iter().filter(|l| l.contains("ditahan")).count(), 3);
        // type-only di wadah auth bukan sehat; auth.apiKey
        // bentuk reader nyata sehat -> old auth tersapu (M2),
        // .env aktif nyata membebaskan old .env (kontrol M1).
        write(&config.join("system/auth.json"),
              "{\"g\":{\"auth\":{\"type\":\"oauth\"}}}" );
        sweep(&config);
        assert!(held[0].exists());
        write(&config.join("system/auth.json"),
              "{\"g\":{\"auth\":{\"apiKey\":\"k\"}}}" );
        write(&config.join("system/.env"), "GEMINI_API_KEY=nyata\n");
        sweep(&config);
        assert!(!held[0].exists() && !held[2].exists() && held[1].exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn per_provider_health_and_empty_candidate_not_held() {
        let root = root("provider");
        let config = root.join(".oopbot");
        // Aktif provider B tidak membebaskan kandidat A (#62).
        let old = root.join(".oopbot.old-1-2147483647-3");
        write(&old.join("system/auth.json"),
              "{\"a\":{\"apiKey\":\"ka\"},\"b\":{\"apiKey\":\"kb\"}}");
        write(&config.join("system/auth.json"), "{\"b\":{\"apiKey\":\"baru\"}}");
        sweep(&config);
        assert!(old.exists(), "provider a satu-satunya tertahan");
        write(&config.join("system/auth.json"),
              "{\"a\":{\"apiKey\":\"x\"},\"b\":{\"apiKey\":\"y\"}}");
        sweep(&config);
        assert!(!old.exists(), "kedua provider aktif: tersapu");
        // Kandidat kosong/korup/tanpa kredensial tidak ditahan.
        let empty = root.join(".oopbot.old-2-2147483647-3");
        write(&empty.join("system/auth.json"), "");
        let corrupt = root.join(".oopbot.restore-3-2147483647-3");
        write(&corrupt.join("system/auth.json"), "{rusak");
        let env_old = root.join(".oopbot.old-4-2147483647-3");
        write(&env_old.join("system/.env"), "GEMINI_API_KEY=k\n");
        write(&config.join("system/.env"), "OPENAI_API_KEY=k\n");
        sweep(&config);
        assert!(!empty.exists() && !corrupt.exists());
        assert!(env_old.exists(), "variabel .env beda tertahan");
        write(&config.join("system/.env"), "GEMINI_API_KEY=baru\n");
        sweep(&config);
        assert!(!env_old.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hold_surface_durable_and_delete_failure_receipt() {
        let root = root("surface");
        let config = root.join(".oopbot");
        let old = root.join(".oopbot.old-1-2147483647-3");
        write(&old.join("system/auth.json"), "{\"a\":{\"apiKey\":\"k\"}}");
        sweep(&config);
        let surface = config.join("data/log/staging-hold.txt");
        let body = std::fs::read_to_string(&surface).unwrap();
        assert!(body.contains(&format!(
            "sebab=salinan-kredensial-satu-satunya path={}", old.display())));
        // Pembaca daftar backup melihat baris yang sama.
        assert_eq!(held_surface_lines(&config), vec![format!(
            "sebab=salinan-kredensial-satu-satunya path={}", old.display())]);
        write(&config.join("system/auth.json"), "{\"a\":{\"apiKey\":\"baru\"}}");
        sweep(&config);
        assert!(!old.exists() && !surface.exists(),
                "terlepas: permukaan ikut hilang");
        assert!(held_surface_lines(&config).is_empty());
        // Gagal hapus ber-receipt (root melewati izin: sel
        // hanya dinilai bila entri benar-benar bertahan).
        let stuck = root.join(".staging-2147483647-9");
        write(&stuck.join("x"), "y");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                &root, std::fs::Permissions::from_mode(0o500)).unwrap();
            let receipts = sweep(&config);
            std::fs::set_permissions(
                &root, std::fs::Permissions::from_mode(0o700)).unwrap();
            if stuck.exists() {
                assert!(receipts.iter().any(|l| l.contains(
                    "guard: staging gagal-hapus path=")
                    && l.contains(" sisa=ada ")), "{receipts:?}");
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
