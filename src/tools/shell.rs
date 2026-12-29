//! Built-in tool `run_shell`, resolusi shell bash/sh (Termux & Linux), serta deteksi perintah destruktif.

use super::{str_arg, truncate_head_tail_bytes, Tool};
use crate::common::machine_home::shell_mentions_machine_path;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::process::Stdio;
use std::time::Duration;

/// Batas output yang dikembalikan ke model (byte), supaya konteks tidak meledak.
const MAX_OUTPUT_BYTES: usize = 20_000;

/// Sesudah pemimpin selesai, pipa ditunggu tutup paling lama segini
/// (preseden git bounded). Anak latar yang memegang pipa lebih lama
/// dari ini tidak lagi menggantung hasil perintah tanpa batas.
const PIPE_JOIN_GRACE: Duration = Duration::from_secs(2);

const TERMUX_DEFAULT_PREFIX: &str = "/data/data/com.termux/files/usr";
pub(super) const TERMUX_DEFAULT_BASH: &str = "/data/data/com.termux/files/usr/bin/bash";

/// Tentukan binary shell untuk mengeksekusi perintah agen dengan preferensi `bash`
/// (`/data/data/com.termux/files/usr/bin/bash` atau `$PREFIX/bin/bash` di Termux, `/bin/bash`
/// di Linux standar) agar fitur seperti `time`, `history`, `[[ ... ]]`, `set -o pipefail`,
/// array, dan brace expansion bekerja; fallback ke `sh` jika `bash` tidak tersedia.
pub fn resolve_command_shell_with<F>(
    env_oopbot_shell: Option<&str>,
    env_shell: Option<&str>,
    env_prefix: Option<&str>,
    env_path: Option<&str>,
    exists: F,
) -> String
where
    F: Fn(&str) -> bool,
{
    if let Some(custom) = env_oopbot_shell.map(str::trim).filter(|s| !s.is_empty()) {
        if !custom.contains('/') || exists(custom) {
            return custom.to_string();
        }
    }

    if let Some(sh) = env_shell.map(str::trim).filter(|s| !s.is_empty()) {
        if (sh == "bash" || sh.ends_with("/bash")) && (!sh.contains('/') || exists(sh)) {
            return sh.to_string();
        }
    }

    if let Some(prefix) = env_prefix
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches('/'))
    {
        let bash_in_prefix = format!("{}/bin/bash", prefix);
        if exists(&bash_in_prefix) {
            return bash_in_prefix;
        }
    }

    if exists(TERMUX_DEFAULT_BASH) {
        return TERMUX_DEFAULT_BASH.to_string();
    }

    for candidate in ["/bin/bash", "/usr/bin/bash"] {
        if exists(candidate) {
            return candidate.to_string();
        }
    }

    if let Some(path_var) = env_path {
        for dir in std::env::split_paths(path_var) {
            let candidate = dir.join("bash");
            let cand_str = candidate.to_string_lossy();
            if exists(&cand_str) {
                return cand_str.into_owned();
            }
        }
    }

    if let Some(prefix) = env_prefix
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches('/'))
    {
        let sh_in_prefix = format!("{}/bin/sh", prefix);
        if exists(&sh_in_prefix) {
            return sh_in_prefix;
        }
    }

    let termux_sh = format!("{}/bin/sh", TERMUX_DEFAULT_PREFIX);
    if exists(&termux_sh) {
        return termux_sh;
    }

    if exists("/bin/sh") {
        return "/bin/sh".to_string();
    }

    "sh".to_string()
}

/// Resolusi shell runtime untuk `run_shell` dan `background`.
pub fn resolve_command_shell() -> String {
    let oopbot_shell = std::env::var("OOPBOT_SHELL").ok();
    let env_shell = std::env::var("SHELL").ok();
    let env_prefix = std::env::var("PREFIX").ok();
    let env_path = std::env::var("PATH").ok();
    resolve_command_shell_with(
        oopbot_shell.as_deref(),
        env_shell.as_deref(),
        env_prefix.as_deref(),
        env_path.as_deref(),
        |p| std::path::Path::new(p).is_file(),
    )
}

/// Buffer satu pipa: kepala + ekor masing-masing sampai batas tampil,
/// plus total byte asli yang pernah lewat. Memori tetap 2× batas
/// tampil seperti sebelumnya, tapi label truncasi kini jujur untuk
/// output berapa pun besarnya — sebelumnya byte sesudah 2× batas
/// dibuang tanpa dihitung, jadi "total" pada label berhenti di
/// 40_000 padahal output aslinya bisa jauh lebih besar, dan ekor
/// output tidak pernah terlihat.
#[derive(Default)]
struct PipeBuffer {
    head: Vec<u8>,
    tail: Vec<u8>,
    total: u64,
}

impl PipeBuffer {
    fn push(&mut self, chunk: &[u8]) {
        self.total = self.total.saturating_add(chunk.len() as u64);
        if self.head.len() < MAX_OUTPUT_BYTES {
            let room = MAX_OUTPUT_BYTES - self.head.len();
            self.head.extend_from_slice(&chunk[..chunk.len().min(room)]);
        }
        if chunk.len() >= MAX_OUTPUT_BYTES {
            self.tail = chunk[chunk.len() - MAX_OUTPUT_BYTES..].to_vec();
        } else {
            self.tail.extend_from_slice(chunk);
            if self.tail.len() > MAX_OUTPUT_BYTES {
                let excess = self.tail.len() - MAX_OUTPUT_BYTES;
                self.tail.drain(..excess);
            }
        }
    }

    fn render(&self) -> String {
        if self.total <= MAX_OUTPUT_BYTES as u64 {
            // Kepala memuat seluruh output.
            return String::from_utf8_lossy(&self.head).into_owned();
        }
        // Byte mentah, bukan string lossy: label menghitung byte
        // mentah terwakili (output biner tidak mengembang di label).
        truncate_head_tail_bytes(
            &self.head,
            &self.tail,
            self.total as usize,
            MAX_OUTPUT_BYTES,
        )
    }
}

/// Kuras satu pipa ke buffer bersama; byte di tengah dibuang tapi
/// tetap dikuras (dan dihitung) agar proses tak macet di pipa penuh.
async fn drain_pipe<R>(mut pipe: R, buf: std::sync::Arc<std::sync::Mutex<PipeBuffer>>)
where
    R: tokio::io::AsyncRead + Unpin,
{
    use tokio::io::AsyncReadExt;
    let mut chunk = [0u8; 8192];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if let Ok(mut guard) = buf.lock() {
                    guard.push(&chunk[..n]);
                }
            }
        }
    }
}

fn take_buffer(buf: &std::sync::Arc<std::sync::Mutex<PipeBuffer>>) -> String {
    buf.lock().map(|g| g.render()).unwrap_or_default()
}

/// Penjaga grup proses: bila future execute dibatalkan (stop user)
/// sebelum anak selesai, grup dibunuh — kill_on_drop hanya membunuh
/// pemimpin dan meninggalkan cucu yatim.
struct GroupGuard(Option<u32>);
impl Drop for GroupGuard {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            crate::common::process_group::signal_process_group(pid, true);
        }
    }
}

/// Semantik tepi sama dengan `background_start`: absent = default 60,
/// nilai hadir wajib integer 1..=600 — invalid ditolak, bukan di-clamp
/// diam-diam (clamp menyembunyikan kesalahan agen pemanggil).
pub(super) fn shell_timeout_secs(args: &Value) -> Result<u64, String> {
    match args.get("timeout_secs") {
        None => Ok(60),
        Some(v) => match v.as_u64() {
            Some(t) if (1..=600).contains(&t) => Ok(t),
            _ => Err(format!(
                "`timeout_secs` tidak valid: {v}. Wajib integer 1-600 detik                  (absent = default 60); untuk kerja lebih lama dari 600 detik                  atau tanpa batas pakai `background_start`."
            )),
        },
    }
}

pub struct RunShell;

#[async_trait]
impl Tool for RunShell {
    fn name(&self) -> &'static str {
        "run_shell"
    }
    fn description(&self) -> &'static str {
        "Execute a shell command (`bash -c`, falling back to `sh -c`) in the current working directory on Linux/Termux. \
         Standard Unix/Linux CLI utilities are available; on Termux, extra packages can be installed via `pkg install -y <name>`. \
         Returns `exit_code`, `stdout`, and `stderr`. \
         The default timeout is 60 seconds: for anything that may run longer (builds, tests, downloads, `sleep`), \
         set `timeout_secs` explicitly (integer 1-600; invalid values are rejected, not clamped) or use `background_start` for unbounded work."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "command": { "type": "string", "description": "Shell command (bash) to execute." },
                "timeout_secs": { "type": "integer", "description": "Execution timeout in seconds (default 60 when absent; values outside integer 1-600 are rejected). Raise it for commands that may exceed a minute; use background_start beyond 600s or for unbounded work." }
            },
            "required": ["command"]
        })
    }
    fn requires_confirmation(&self) -> bool {
        false
    }
    fn requires_confirmation_for_args(&self, args: &Value) -> bool {
        let cmd = args["command"].as_str().unwrap_or("").trim();
        is_dangerous_shell_command(cmd)
    }
    fn preview(&self, args: &Value) -> String {
        format!("$ {}", args["command"].as_str().unwrap_or("<kosong>"))
    }

    async fn execute(&self, args: &Value) -> Result<Value, String> {
        let command = str_arg(args, "command")?;
        let timeout = shell_timeout_secs(args)?;
        let shell = resolve_command_shell();

        let mut cmd = tokio::process::Command::new(&shell);
        cmd.arg("-c")
            .arg(command)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        {
            // Process group sendiri: timeout membunuh seluruh turunan,
            // bukan hanya shell-nya (cucu yatim tak lanjut diam-diam).
            cmd.process_group(0);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("gagal menjalankan {}: {}", shell, e))?;
        let pid = child.id();
        let mut group_guard = GroupGuard(pid);

        // Baca kedua pipa konkuren ke buffer bersama supaya output parsial
        // selamat saat timeout (wait_with_output membuangnya).
        let stdout_buf = std::sync::Arc::new(std::sync::Mutex::new(PipeBuffer::default()));
        let stderr_buf = std::sync::Arc::new(std::sync::Mutex::new(PipeBuffer::default()));
        let mut readers = Vec::new();
        if let Some(out) = child.stdout.take() {
            readers.push(tokio::spawn(drain_pipe(out, stdout_buf.clone())));
        }
        if let Some(err) = child.stderr.take() {
            readers.push(tokio::spawn(drain_pipe(err, stderr_buf.clone())));
        }

        match tokio::time::timeout(Duration::from_secs(timeout), child.wait()).await {
            Err(_) => {
                let _ = crate::common::process_group::terminate_child(
                    &mut child,
                    crate::common::process_group::SIGTERM_GRACE,
                )
                .await;
                group_guard.0 = None;
                for r in readers {
                    let _ = tokio::time::timeout(Duration::from_millis(200), r).await;
                }
                let stdout = take_buffer(&stdout_buf);
                let stderr = take_buffer(&stderr_buf);
                let guard = crate::common::guard_receipt::record(
                    crate::common::guard_receipt::timeout_line("run_shell", timeout),
                );
                Err(format!(
                    "timeout setelah {} detik; proses dihentikan. \
                     Naikkan `timeout_secs` (maks 600) untuk perintah yang memang lama, \
                     atau pakai `background_start` untuk kerja tanpa batas.\n\
                     stdout parsial:\n{}\nstderr parsial:\n{}\n{}",
                    timeout,
                    if stdout.is_empty() {
                        "(kosong)"
                    } else {
                        &stdout
                    },
                    if stderr.is_empty() {
                        "(kosong)"
                    } else {
                        &stderr
                    },
                    guard,
                ))
            }
            Ok(Err(e)) => {
                // Guard sengaja tetap hidup: drop-nya membunuh grup,
                // pembaca pipa lepas ke EOF, tidak ada yatim.
                Err(format!("gagal menunggu proses: {}", e))
            }
            Ok(Ok(status)) => {
                // Pemimpin selesai bukan berarti pipa tutup: anak latar
                // bisa memegangnya (`sleep 100 & echo hi`). Guard grup
                // tetap hidup selama join — stop user di jendela ini
                // membunuh grup lewat Drop — dan join dibatasi; pipa
                // yang tidak tutup sesudah grace berarti grup dihentikan
                // ber-receipt, bukan hang sepanjang anak latar itu.
                // Kerja latar tanpa batas tempatnya `background_start`.
                let deadline = tokio::time::Instant::now() + PIPE_JOIN_GRACE;
                let mut pipe_open = false;
                let mut pending = Vec::new();
                for mut r in readers {
                    match tokio::time::timeout_at(deadline, &mut r).await {
                        Ok(_) => {}
                        Err(_) => {
                            pipe_open = true;
                            pending.push(r);
                        }
                    }
                }
                let mut stderr = take_buffer(&stderr_buf);
                if pipe_open {
                    if let Some(p) = pid {
                        crate::common::process_group::signal_process_group(p, true);
                    }
                    // Satu deadline drain bersama untuk semua reader
                    // (task reader berjalan paralel), bukan 200ms
                    // sekuensial per reader: batas join persis
                    // grace + 200ms berapa pun reader tertunda.
                    let drain_deadline =
                        tokio::time::Instant::now() + Duration::from_millis(200);
                    for mut r in pending {
                        if tokio::time::timeout_at(drain_deadline, &mut r)
                            .await
                            .is_err()
                        {
                            r.abort();
                        }
                    }
                    // Output yang sempat terkuras sebelum grup mati tetap
                    // terbaca; baris guard yang sama tampil di hasil dan
                    // tercatat di log.
                    stderr = take_buffer(&stderr_buf);
                    let guard = crate::common::guard_receipt::record(
                        crate::common::guard_receipt::pipe_line(
                            "run_shell",
                            PIPE_JOIN_GRACE.as_secs(),
                            pid,
                        ),
                    );
                    if !stderr.is_empty() && !stderr.ends_with('\n') {
                        stderr.push('\n');
                    }
                    stderr.push_str(&guard);
                }
                group_guard.0 = None;
                Ok(json!({
                    "exit_code": status.code(),
                    "stdout": take_buffer(&stdout_buf),
                    "stderr": stderr,
                }))
            }
        }
    }
}

/// Deteksi apakah suatu perintah shell berpotensi destruktif/berbahaya terhadap sistem
/// atau repositori (misalnya `rm -rf`, format disk, shutdown, git reset --hard, dsb.).
///
/// Perintah aman seperti `ls`, `cat`, `cargo test`, `git status`, `git diff`, `mkdir`
/// akan mengembalikan `false` agar agen dapat bekerja otonom tanpa mengganggu user.
pub fn is_dangerous_shell_command(cmd: &str) -> bool {
    // Machine-owned ~/.oopbot files (auth.json, sessions/, …) are refused
    // to the file tools outright; shell cannot be path-guarded the same
    // way, so merely naming one makes the command confirmation-gated —
    // the user, not the agent, decides whether it runs.
    if shell_mentions_machine_path(cmd) {
        return true;
    }
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return false;
    }

    // Deteksi fork-bomb klasik
    let compact = trimmed.replace(' ', "");
    if compact.contains(":(){:|:&};:") || compact.contains(":(){:|:&}") {
        return true;
    }

    // Pisahkan multi-command pipeline / chaining: ;, &&, ||, |, \n, &
    let normalized = trimmed
        .replace("&&", "\n")
        .replace("||", "\n")
        .replace([';', '|', '&'], "\n");

    for raw_sub in normalized.lines() {
        let sub = raw_sub.trim();
        if sub.is_empty() {
            continue;
        }

        // Cek redirection berbahaya ke block device atau filesystem (/dev/sd*, /dev/block/*, dsb.)
        // Mengecualikan device aman umum: /dev/null, /dev/zero, /dev/full, /dev/random, /dev/urandom, /dev/tty*, /dev/pts/*, /dev/stdout, /dev/stderr
        if let Some(dev_idx) = sub.find("> /dev/") {
            let target = &sub[dev_idx + "> /dev/".len()..];
            let dev_target = target.split_whitespace().next().unwrap_or("");
            let safe_devs = ["null", "zero", "full", "random", "urandom", "stdout", "stderr"];
            let is_safe_dev = safe_devs.contains(&dev_target)
                || dev_target.starts_with("pts/")
                || dev_target.starts_with("tty");
            if !is_safe_dev {
                return true;
            }
        }

        let words: Vec<&str> = sub.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }

        // Lewati env variable bindings di awal (misal FOO=bar BAZ=1 cmd ...)
        let mut idx = 0;
        while idx < words.len() && words[idx].contains('=') && !words[idx].starts_with('-') {
            idx += 1;
        }
        if idx >= words.len() {
            continue;
        }

        // Lewati command wrapper seperti sudo, doas, busybox, toybox, exec, command, time
        while idx < words.len()
            && ["sudo", "doas", "busybox", "toybox", "exec", "command", "builtin", "time"]
                .contains(&words[idx])
        {
            idx += 1;
        }
        if idx >= words.len() {
            continue;
        }
        let base_cmd = words[idx];

        let base_cmd_name = std::path::Path::new(base_cmd)
            .file_name()
            .and_then(|f| f.to_str())
            .unwrap_or(base_cmd);

        let args = &words[idx + 1..];

        match base_cmd_name {
            "rm" => {
                // Berbahaya jika ada flag rekursif: -r, -R, --recursive, -rf, -fr, dsb.
                let has_recursive = args.iter().any(|arg| {
                    if *arg == "--recursive" {
                        return true;
                    }
                    if arg.starts_with('-') && !arg.starts_with("--") {
                        let flags = &arg[1..];
                        return flags.contains('r') || flags.contains('R');
                    }
                    false
                });
                if has_recursive {
                    return true;
                }
                // Berbahaya jika target adalah root, home, atau wildcard berisiko
                let targets_root_or_all = args.iter().any(|arg| {
                    let a = arg.trim_matches(|c| c == '\'' || c == '"');
                    matches!(a, "/" | "/*" | "~" | "~/*" | "*" | ".*")
                });
                if targets_root_or_all {
                    return true;
                }
            }
            "rmdir" => return true,
            "mkfs" | "fdisk" | "parted" | "gdisk" | "sfdisk" | "wipefs" | "shred" => return true,
            cmd if cmd.starts_with("mkfs.") => return true,
            "dd" => {
                // Cek apakah menulis ke block device
                for arg in args {
                    if let Some(target) = arg.strip_prefix("of=/dev/") {
                        let safe_devs = ["null", "zero", "full", "random", "urandom", "stdout", "stderr"];
                        let is_safe = safe_devs.contains(&target)
                            || target.starts_with("pts/")
                            || target.starts_with("tty");
                        if !is_safe {
                            return true;
                        }
                    }
                }
            }
            "reboot" | "shutdown" | "poweroff" | "halt" => return true,
            "init" => {
                if args.iter().any(|&a| a == "0" || a == "6") {
                    return true;
                }
            }
            "git" => {
                // Periksa subcommand git
                if !args.is_empty() {
                    match args[0] {
                        "reset" if args.contains(&"--hard") => return true,
                        "clean" => {
                            let has_force = args.iter().any(|arg| {
                                if *arg == "--force" {
                                    return true;
                                }
                                if arg.starts_with('-') && !arg.starts_with("--") {
                                    return arg[1..].contains('f');
                                }
                                false
                            });
                            if has_force {
                                return true;
                            }
                        }
                        "push" => {
                            let has_force = args.iter().any(|arg| {
                                *arg == "--force"
                                    || *arg == "-f"
                                    || *arg == "--force-with-lease"
                                    || arg.starts_with('+')
                            });
                            if has_force {
                                return true;
                            }
                        }
                        "branch" if args.contains(&"-D") => return true,
                        "checkout" if args.iter().any(|&a| a == "-f" || a == "--force") => {
                            return true;
                        }
                        _ => {}
                    }
                }
            }
            "chmod" | "chown" => {
                let has_recursive = args.iter().any(|arg| *arg == "-R" || *arg == "--recursive");
                if has_recursive {
                    let targets_system = args.iter().any(|arg| {
                        let a = arg.trim_matches(|c| c == '\'' || c == '"');
                        matches!(
                            a,
                            "/" | "/system" | "/data" | "/vendor" | "/etc" | "/bin" | "/usr" | "~" | "$HOME"
                        )
                    });
                    if targets_system {
                        return true;
                    }
                }
            }
            "fastboot" | "flash_image" => return true,
            _ => {}
        }
    }

    false
}
