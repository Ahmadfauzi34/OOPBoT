//! Satu helper terminasi grup proses untuk semua jalur spawn.
//!
//! Timeout/stop harus membunuh seluruh turunan, bukan hanya pemimpin:
//! SIGTERM ke grup, jeda singkat, lalu SIGKILL ke grup. Anak yang
//! di-spawn dengan `process_group(0)` (atau `setsid`) adalah pemimpin
//! grupnya sendiri, jadi pgid == pid anak.

use std::time::Duration;

/// Jeda baku sesudah SIGTERM sebelum SIGKILL grup.
pub(crate) const SIGTERM_GRACE: Duration = Duration::from_millis(500);

/// Sinyal pertama terminasi grup: SIGTERM untuk jalur umum, SIGHUP
/// untuk tutup terminal PTY (shell interaktif mengabaikan SIGTERM,
/// SIGHUP adalah sinyal tutup terminal yang ia hormati).
#[derive(Clone, Copy)]
enum GroupSignal {
    Term,
    Hup,
    Kill,
}

fn signal_process_group_with(pgid: u32, sig: GroupSignal) -> bool {
    if pgid == 0 {
        return false;
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let sig = match sig {
            GroupSignal::Term => libc::SIGTERM,
            GroupSignal::Hup => libc::SIGHUP,
            GroupSignal::Kill => libc::SIGKILL,
        };
        // SAFETY: killpg dengan pgid anak yang kita spawn sendiri.
        unsafe { libc::killpg(pgid as libc::pid_t, sig) == 0 }
    }
    #[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
    {
        let sig_name = match sig {
            GroupSignal::Term => "TERM",
            GroupSignal::Hup => "HUP",
            GroupSignal::Kill => "KILL",
        };
        std::process::Command::new("kill")
            .args(["-s", sig_name, "--", &format!("-{pgid}")])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        let _ = sig;
        false
    }
}

/// Kirim sinyal ke seluruh grup proses `pgid`. `force_kill` memilih
/// SIGKILL, selain itu SIGTERM. Mengembalikan true bila sinyal terkirim
/// (grup masih ada).
pub(crate) fn signal_process_group(pgid: u32, force_kill: bool) -> bool {
    signal_process_group_with(
        pgid,
        if force_kill {
            GroupSignal::Kill
        } else {
            GroupSignal::Term
        },
    )
}

/// Apakah masih ada anggota grup proses `pgid`.
pub(crate) fn process_group_alive(pgid: u32) -> bool {
    if pgid == 0 {
        return false;
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        // SAFETY: sinyal 0 hanya memeriksa eksistensi grup.
        unsafe { libc::killpg(pgid as libc::pid_t, 0) == 0 }
    }
    #[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
    {
        std::process::Command::new("kill")
            .args(["-s", "0", "--", &format!("-{pgid}")])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Terminasi anak tokio beserta grupnya: SIGTERM grup, lalu tunggu
/// sampai grup kosong atau `grace` habis — bukan hanya pemimpinnya,
/// karena cucu bisa sedang cleanup lambat sesudah pemimpin mati.
/// SIGKILL grup hanya sesudah deadline itu, supaya cucu yang
/// mengabaikan SIGTERM tidak tertinggal yatim.
pub(crate) async fn terminate_child(
    child: &mut tokio::process::Child,
    grace: Duration,
) -> std::io::Result<std::process::ExitStatus> {
    let pid = child.id();
    if let Some(p) = pid {
        signal_process_group(p, false);
    }
    let deadline = tokio::time::Instant::now() + grace;
    let res = match tokio::time::timeout_at(deadline, child.wait()).await {
        Ok(res) => res,
        Err(_) => {
            if let Some(p) = pid {
                signal_process_group(p, true);
            }
            let _ = child.start_kill();
            child.wait().await
        }
    };
    if let Some(p) = pid {
        // Pemimpin sudah mati; beri sisa grace ke anggota grup lain.
        while process_group_alive(p) && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        if process_group_alive(p) {
            signal_process_group(p, true);
        }
    }
    res
}

/// Versi sinkron untuk jalur std (git bounded).
pub(crate) fn terminate_std_child(
    child: &mut std::process::Child,
    grace: Duration,
) -> std::io::Result<std::process::ExitStatus> {
    terminate_std_child_with(child, grace, GroupSignal::Term)
}

/// Tutup terminal PTY: sinyal pertama SIGHUP, bukan SIGTERM. Shell
/// interaktif mengabaikan SIGTERM, jadi grace sesudahnya tidak membeli
/// apa-apa dan tiap tutup membayar grace penuh sebelum SIGKILL;
/// SIGHUP adalah sinyal tutup terminal yang shell hormati, jadi grace
/// yang sama kini benar-benar jendela cleanup dan tutup yang normal
/// selesai jauh sebelum deadline. Sapuan SIGKILL sesudah deadline
/// tidak berubah.
pub(crate) fn terminate_std_child_hup(
    child: &mut std::process::Child,
    grace: Duration,
) -> std::io::Result<std::process::ExitStatus> {
    terminate_std_child_with(child, grace, GroupSignal::Hup)
}

fn terminate_std_child_with(
    child: &mut std::process::Child,
    grace: Duration,
    first: GroupSignal,
) -> std::io::Result<std::process::ExitStatus> {
    let pid = child.id();
    signal_process_group_with(pid, first);
    let deadline = std::time::Instant::now() + grace;
    loop {
        match child.try_wait()? {
            Some(status) => {
                // Pemimpin mati bukan berarti grup kosong: tunggu sisa
                // grace untuk cleanup cucu sebelum sapuan SIGKILL.
                while process_group_alive(pid) && std::time::Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(10));
                }
                if process_group_alive(pid) {
                    signal_process_group(pid, true);
                }
                return Ok(status);
            }
            None if std::time::Instant::now() >= deadline => break,
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    signal_process_group(pid, true);
    let _ = child.kill();
    let status = child.wait()?;
    if process_group_alive(pid) {
        signal_process_group(pid, true);
    }
    Ok(status)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn pid_alive(pid: u32) -> bool {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        unsafe {
            libc::kill(pid as libc::pid_t, 0) == 0
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        {
            std::process::Command::new("kill")
                .args(["-s", "0", "--", &pid.to_string()])
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        }
    }

    async fn spawn_with_grandchild(
        script: &str,
    ) -> (tokio::process::Child, u32, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "oopbot-pg-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pid_file = dir.join("grandchild.pid");
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c")
            .arg(format!(
                "{script} sleep 30 & echo $! > {}; wait",
                pid_file.display()
            ))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);
        let child = cmd.spawn().unwrap();
        let mut grandchild = 0;
        for _ in 0..100 {
            if let Ok(s) = std::fs::read_to_string(&pid_file) {
                if let Ok(p) = s.trim().parse::<u32>() {
                    grandchild = p;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(grandchild > 0, "cucu tidak lahir");
        assert!(pid_alive(grandchild));
        (child, grandchild, dir)
    }

    async fn assert_dead(pid: u32) {
        for _ in 0..100 {
            if !pid_alive(pid) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("pid {pid} masih hidup (yatim)");
    }

    #[tokio::test]
    async fn terminate_kills_grandchild_too() {
        let (mut child, grandchild, dir) = spawn_with_grandchild("").await;
        terminate_child(&mut child, Duration::from_millis(500))
            .await
            .unwrap();
        assert_dead(grandchild).await;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn terminate_escalates_to_sigkill_when_term_ignored() {
        let (mut child, grandchild, dir) = spawn_with_grandchild("trap '' TERM;").await;
        let start = std::time::Instant::now();
        terminate_child(&mut child, Duration::from_millis(150))
            .await
            .unwrap();
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_dead(grandchild).await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Cucu yang cleanup-nya lambat sesudah SIGTERM: pemimpin mati
    /// seketika, cucu butuh ~300 ms menulis penanda selesai. Grace
    /// harus menunggu grup kosong sampai deadline, bukan menyapu
    /// SIGKILL begitu pemimpin mati.
    fn slow_cleanup_script(dir: &std::path::Path) -> (String, std::path::PathBuf) {
        let done = dir.join("cleanup.done");
        let pid_file = dir.join("grandchild.pid");
        let script = format!(
            "sh -c 'trap \"sleep 0.3; touch {}; exit 0\" TERM; \
             while true; do sleep 0.05; done' & echo $! > {}; wait",
            done.display(),
            pid_file.display()
        );
        (script, done)
    }

    fn slow_cleanup_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "oopbot-pg-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn terminate_waits_for_slow_grandchild_cleanup() {
        let dir = slow_cleanup_dir("slow");
        let (script, done) = slow_cleanup_script(&dir);
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c")
            .arg(script)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);
        let mut child = cmd.spawn().unwrap();
        // Tunggu cucu lahir + trap terpasang sebelum terminasi.
        tokio::time::sleep(Duration::from_millis(200)).await;
        let start = std::time::Instant::now();
        terminate_child(&mut child, Duration::from_secs(2))
            .await
            .unwrap();
        assert!(
            done.exists(),
            "cleanup cucu terpotong SIGKILL sebelum selesai"
        );
        assert!(start.elapsed() >= Duration::from_millis(250));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Shell interaktif PTY mengabaikan SIGTERM tapi hormat SIGHUP:
    /// terminasi HUP selesai jauh sebelum grace habis, bukan membayar
    /// grace penuh seperti jalur TERM pada proses yang sama.
    #[test]
    fn terminate_std_hup_exits_before_grace_when_term_ignored() {
        use std::os::unix::process::CommandExt;
        let dir = slow_cleanup_dir("hup");
        let marker = dir.join("hup.done");
        let script = format!(
            "trap '' TERM; trap 'touch {}; exit 0' HUP; \
             while true; do sleep 0.05; done",
            marker.display()
        );
        let mut child = std::process::Command::new("sh")
            .arg("-c")
            .arg(script)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let start = std::time::Instant::now();
        terminate_std_child_hup(&mut child, Duration::from_secs(5)).unwrap();
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "HUP membayar grace: {:?}",
            start.elapsed()
        );
        assert!(marker.exists(), "trap HUP tidak jalan");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn terminate_std_waits_for_slow_grandchild_cleanup() {
        use std::os::unix::process::CommandExt;
        let dir = slow_cleanup_dir("slow-std");
        let (script, done) = slow_cleanup_script(&dir);
        let mut child = std::process::Command::new("sh")
            .arg("-c")
            .arg(script)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        terminate_std_child(&mut child, Duration::from_secs(2)).unwrap();
        assert!(
            done.exists(),
            "cleanup cucu terpotong SIGKILL sebelum selesai (std)"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
