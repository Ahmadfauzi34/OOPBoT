//! Pemilik + umur staging: identitas pid dan cap umur sapuan.

use std::path::Path;

/// Pemilik staging masih proses oopbot yang sama? Pid yang
/// dipakai ulang proses lain (cmdline terbaca, bukan oopbot)
/// atau zombie (cmdline kosong) bukan pemilik: basi. Cmdline
/// tak terbaca selain NotFound = pertahankan (fail-safe);
/// non-unix tak bisa menilai, dibatasi cap umur di sapuan.
pub(super) fn owner_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        match std::fs::read(format!("/proc/{}/cmdline", pid)) {
            Ok(cmd) => String::from_utf8_lossy(&cmd)
                .to_ascii_lowercase().contains("oopbot"),
            Err(e) => e.kind() != std::io::ErrorKind::NotFound,
        }
    }
    #[cfg(not(unix))]
    { let _ = pid; true }
}

/// Umur entri: cap waktu tertanam nama `.restore-`/`.old-`
/// (mtime dir hasil rename bisa jauh lebih tua dari operasinya),
/// selain itu mtime berkas/dir staging.
pub(super) fn entry_age(name: &str, base: &str, path: &Path) -> Option<std::time::Duration> {
    let embedded = name.strip_prefix(&format!("{}.restore-", base))
        .or_else(|| name.strip_prefix(&format!("{}.old-", base)))
        .and_then(|t| t.split('-').next()?.parse::<u64>().ok());
    if let Some(ms) = embedded {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64;
        return Some(std::time::Duration::from_millis(now.saturating_sub(ms)));
    }
    path.symlink_metadata().and_then(|m| m.modified()).ok()
        .and_then(|t| t.elapsed().ok())
}

/// Baris permukaan retensi untuk pembaca daftar backup (UI):
/// sebab + path persis tiap entri tertahan, kosong bila tak ada.
pub(in crate::interfaces::host::backups) fn held_surface_lines(config_dir: &Path) -> Vec<String> {
    std::fs::read_to_string(config_dir.join("data/log/staging-hold.txt"))
        .map(|body| body.lines().filter(|l| !l.is_empty())
            .map(str::to_string).collect())
        .unwrap_or_default()
}


#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    fn root(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "oopbot_staging_owner_{}_{}_{}", name, std::process::id(), nanos));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".oopbot")).unwrap();
        dir
    }

    fn write(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    fn sweep(config: &Path) {
        super::super::sweep_receipts(config, std::time::Duration::from_secs(3600));
    }

    #[cfg(unix)]
    #[test]
    fn pid_reuse_swept_live_oopbot_kept_age_cap_sweeps() {
        let root = root("reuse");
        let config = root.join(".oopbot");
        // Pid dipakai ulang proses bukan-oopbot: basi seketika.
        let mut sleeper = std::process::Command::new("sleep")
            .arg("30").spawn().unwrap();
        let reused = root.join(format!(".staging-{}-1", sleeper.id()));
        write(&reused.join("x"), "y");
        // Pemilik oopbot hidup (argv0 bernama oopbot): dipertahankan.
        let fake = root.join("oopbot");
        std::os::unix::fs::symlink("/bin/sleep", &fake).unwrap();
        let mut owner = std::process::Command::new(&fake)
            .arg("30").spawn().unwrap();
        let kept = root.join(format!(".staging-{}-2", owner.id()));
        write(&kept.join("x"), "y");
        sweep(&config);
        assert!(!reused.exists(), "pid reuse bukan-oopbot tersapu");
        assert!(kept.exists(), "pemilik oopbot hidup dipertahankan");
        let _ = sleeper.kill(); let _ = owner.kill();
        let _ = sleeper.wait(); let _ = owner.wait();
        // Cap 24 jam: cap waktu tertanam tua menyapu walau pid
        // sendiri; tanpa kandidat kredensial tidak ditahan.
        let old_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64
            - 25 * 3600 * 1000;
        let aged = root.join(format!(
            ".oopbot.old-{}-{}-3", old_ms, std::process::id()));
        write(&aged.join("system/settings.json"), "{}");
        sweep(&config);
        assert!(!aged.exists(), "cap umur menyapu pemilik hidup");
        let _ = std::fs::remove_dir_all(&root);
    }
}
