//! Pemilik + umur staging: identitas pid dan cap umur sapuan.

use std::path::Path;

/// Pure cmdline classification: oopbot substring (case-insensitive,
/// lossy) is alive; empty (zombie) and NotFound are dead; any
/// other read error keeps the entry (fail-safe).
pub(super) fn classify_cmdline(read: &std::io::Result<Vec<u8>>) -> bool {
    match read {
        Ok(cmd) => String::from_utf8_lossy(cmd)
            .to_ascii_lowercase().contains("oopbot"),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Owner still a live oopbot process? Non-unix cannot tell;
/// the age cap in the sweep bounds it.
pub(super) fn owner_alive(pid: u32) -> bool {
    #[cfg(unix)]
    { classify_cmdline(&std::fs::read(format!("/proc/{}/cmdline", pid))) }
    #[cfg(not(unix))]
    { let _ = pid; true }
}

/// Pure stale decision. Self pid: age cap only. Other pid: dead
/// owner or age cap. No pid: max_age. Age cap is 24h.
pub(super) fn stale_decision(
    pid: Option<u32>,
    self_pid: u32,
    alive: bool,
    age: Option<std::time::Duration>,
    max_age: std::time::Duration,
) -> bool {
    let over_cap = age.is_some_and(|a| a >= std::time::Duration::from_secs(24 * 3600));
    match pid {
        Some(p) if p == self_pid => over_cap,
        Some(_) => !alive || over_cap,
        None => age.is_some_and(|a| a >= max_age),
    }
}

/// Entry age: embedded `.restore-`/`.old-` stamp first (a renamed
/// dir mtime can predate the operation), else mtime.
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
    use std::time::Duration;

    fn root(name: &str) -> PathBuf {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "oopbot_staging_owner_{}_{}_{}", name, std::process::id(), seq));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".oopbot")).unwrap();
        dir
    }

    fn write(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    #[test]
    fn pid_reuse_swept_live_oopbot_kept_age_cap_sweeps() {
        let root = root("reuse");
        let config = root.join(".oopbot");
        // Fixed probe map; MAX pids never collide with a real pid.
        // Probe panics on self/no-pid: it runs for other pids only.
        let probe = |pid: u32| match pid {
            u32::MAX => false,
            p if p == u32::MAX - 1 => true,
            other => panic!("probe called for pid {other}"),
        };
        let reused = root.join(format!(".staging-{}-1", u32::MAX));
        write(&reused.join("x"), "y");
        let kept = root.join(format!(".staging-{}-2", u32::MAX - 1));
        write(&kept.join("x"), "y");
        // Embedded stamp 0 is a real stamp: always past the cap.
        let aged = root.join(format!(".oopbot.old-0-{}-3", std::process::id()));
        write(&aged.join("system/settings.json"), "{}");
        let no_pid = root.join(".staging-abc-4");
        write(&no_pid.join("x"), "y");
        // Huge max_age: no-pid kept however long the runner stalls;
        // the exact max_age boundary is pinned in the grid below.
        super::super::sweep_receipts_with(&config, Duration::MAX, &probe);
        assert!(!reused.exists(), "reused pid swept");
        assert!(kept.exists(), "live owner kept");
        assert!(!aged.exists(), "age cap sweeps live owner");
        assert!(no_pid.exists(), "fresh no-pid entry kept");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn wrapper_sweeps_dead_pid_and_probe_matches_classify() {
        let root = root("wrapper");
        let config = root.join(".oopbot");
        let dead = root.join(format!(".staging-{}-1", u32::MAX));
        write(&dead.join("x"), "y");
        super::super::sweep_receipts(&config, Duration::from_secs(3600));
        assert!(!dead.exists(), "real wrapper sweeps dead pid");
        let own = std::fs::read(format!("/proc/{}/cmdline", std::process::id()));
        assert_eq!(super::owner_alive(std::process::id()),
            super::classify_cmdline(&own));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn stale_decision_grid() {
        let h = Duration::from_secs(3600);
        let cap = Duration::from_secs(24 * 3600);
        let d = super::stale_decision;
        // Other pid: dead swept, live kept, live past cap swept.
        assert!(d(Some(7), 9, false, Some(Duration::ZERO), h));
        assert!(!d(Some(7), 9, true, Some(cap - Duration::from_secs(1)), h));
        assert!(d(Some(7), 9, true, Some(cap), h));
        // Self pid: cap only, alive flag ignored.
        assert!(!d(Some(9), 9, false, Some(cap - Duration::from_secs(1)), h));
        assert!(d(Some(9), 9, false, Some(cap), h));
        // No pid: max_age boundary; unknown age kept.
        assert!(!d(None, 9, false, Some(h - Duration::from_secs(1)), h));
        assert!(d(None, 9, false, Some(h), h));
        assert!(!d(None, 9, false, None, h));
        assert!(!d(Some(7), 9, true, None, h));
    }

    #[test]
    fn classify_cmdline_grid() {
        let c = super::classify_cmdline;
        assert!(c(&Ok(b"/usr/bin/OOPBoT\0serve\0".to_vec())));
        assert!(c(&Ok(b"nap\0--oopbot-flag\0".to_vec()))); // stated bound
        assert!(!c(&Ok(b"/bin/nap\030\0".to_vec())));
        assert!(!c(&Ok(Vec::new()))); // zombie
        assert!(!c(&Err(std::io::Error::from(std::io::ErrorKind::NotFound))));
        assert!(c(&Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))));
    }

    #[test]
    fn embedded_stamp_zero_is_age_not_absent() {
        let root = root("stamp");
        let aged = root.join(format!(".oopbot.old-0-{}-3", std::process::id()));
        write(&aged.join("x"), "y");
        let age = super::entry_age(
            &format!(".oopbot.old-0-{}-3", std::process::id()), ".oopbot", &aged);
        assert!(age.is_some_and(|a| a >= Duration::from_secs(24 * 3600)));
        // Future embedded stamp saturates to zero age, kept.
        let future = format!(".oopbot.old-{}-{}-4", u64::MAX, std::process::id());
        assert_eq!(super::entry_age(&future, ".oopbot", &aged), Some(Duration::ZERO));
        let _ = std::fs::remove_dir_all(&root);
    }
}
