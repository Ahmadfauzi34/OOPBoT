use super::shell::{shell_timeout_secs, TERMUX_DEFAULT_BASH};
use super::*;
use serde_json::json;

#[test]
fn truncate_respects_char_boundary() {
    let s = "ééééé"; // 2 byte per char
    let t = truncate(s, 3);
    assert!(t.starts_with("é"));
    assert!(t.contains("terpotong"));
}

/// Parse label `[terpotong: menampilkan A dari B byte, tengah C byte
/// dibuang]` dari teks hasil truncasi; kembalikan (A, B, C, panjang label).
fn parse_truncation_label(text: &str) -> (usize, usize, usize, usize) {
    let start = text
        .find("[terpotong: menampilkan ")
        .expect("label truncasi tidak ada");
    let end = text[start..].find(']').expect("label tidak tertutup") + start;
    let label = &text[start..=end];
    let nums: Vec<usize> = label
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .map(|part| part.parse().unwrap())
        .collect();
    assert_eq!(nums.len(), 3, "label harus memuat A, B, C: {label}");
    (nums[0], nums[1], nums[2], label.len())
}

#[test]
fn one_mb_tool_result_text_label_matches_byte_counts() {
    // Falsifier PR2: hasil 1 MB terpotong, labelnya cocok hitungan byte.
    let input = format!(
        "HEAD{}MIDDLE{}TAIL",
        "a".repeat(499_993),
        "b".repeat(499_993)
    );
    assert_eq!(input.len(), 1_000_000);
    let out = truncate_tool_result_text(&input, 20_000);
    assert!(out.len() <= 20_000, "hasil {} byte melewati batas", out.len());
    assert!(out.starts_with("HEAD"), "kepala hilang");
    assert!(out.ends_with("TAIL"), "ekor hilang");
    assert!(!out.contains("MIDDLE"), "tengah seharusnya dibuang");
    let (shown, total, dropped, label_len) = parse_truncation_label(&out);
    assert_eq!(total, 1_000_000);
    assert_eq!(shown + dropped, total, "A + C harus sama dengan B");
    // A adalah byte asli yang benar-benar tampil: seluruh output
    // dikurangi label dan dua newline pemisahnya.
    assert_eq!(shown, out.len() - label_len - 2);
}

#[test]
fn large_json_tool_result_shrinks_longest_field_keeping_structure() {
    // Hasil objek besar: field string terpanjang disusutkan berlabel,
    // struktur dan field lain utuh, serialisasi akhir muat cap.
    let result = json!({ "exit_code": 0, "stdout": "x".repeat(1_000_000) });
    let shrunk = truncate_tool_result_for_context(result, 10_000);
    assert_eq!(shrunk["exit_code"], json!(0));
    let stdout = shrunk["stdout"].as_str().expect("stdout harus tetap string");
    let (shown, total, dropped, _) = parse_truncation_label(stdout);
    assert_eq!(total, 1_000_000, "label menamai total field asli");
    assert_eq!(shown + dropped, total);
    assert!(
        serde_json::to_string(&shrunk).unwrap().len() <= 10_000,
        "hasil terserialisasi melewati batas konteks"
    );

    // Hasil kecil lolos apa adanya sebagai nilai, bukan teks.
    let small = json!({ "ok": true });
    assert_eq!(truncate_tool_result_for_context(small.clone(), 10_000), small);
}

#[test]
fn whole_field_under_its_cap_is_not_wrapped_by_escaping_overhead() {
    // Kurasi #171-1: content utuh di bawah cap field 100_000, tapi
    // escaping newline mendorong serialisasi melewati cap konteks
    // yang sama. Dulu: wrapper, tengah dibuang, struktur hilang.
    // Kini: content disusutkan seperlunya berlabel, field lain utuh,
    // `truncated` dibalik jujur.
    let content = "baris kode yang cukup panjang untuk file nyata\n".repeat(2_100);
    assert!(content.len() < 100_000, "content {} harus di bawah cap field", content.len());
    let result = json!({
        "path": "src/main.rs",
        "content": content,
        "truncated": false,
        "total_lines": 2_100,
    });
    assert!(
        serde_json::to_string(&result).unwrap().len() > MAX_TOOL_RESULT_CONTEXT_BYTES,
        "fixture harus melewati cap konteks lewat escaping"
    );
    let out = truncate_tool_result_for_context(result, MAX_TOOL_RESULT_CONTEXT_BYTES);
    assert_eq!(out["path"], json!("src/main.rs"));
    assert_eq!(out["total_lines"], json!(2_100));
    assert_eq!(out["truncated"], json!(true), "truncated harus jujur");
    assert!(out.get("text").is_none(), "tidak boleh jadi wrapper: {out:.120}");
    let shown_content = out["content"].as_str().unwrap();
    let (shown, total, dropped, _) = parse_truncation_label(shown_content);
    assert_eq!(shown + dropped, total);
    assert!(
        serde_json::to_string(&out).unwrap().len() <= MAX_TOOL_RESULT_CONTEXT_BYTES,
        "hasil akhir melewati cap konteks"
    );
}

#[test]
fn shrink_inserts_truncated_flag_and_handles_many_medium_fields() {
    // Formal #58: objek tanpa `truncated` yang disusutkan mendapat
    // flag jujur; 200 field x 1000 byte tidak kehabisan fuel.
    let mut map = serde_json::Map::new();
    for i in 0..200 {
        map.insert(format!("f{i}"), json!("y".repeat(1_000)));
    }
    let result = Value::Object(map);
    let out = truncate_tool_result_for_context(result, 100_000);
    assert_eq!(out["truncated"], json!(true), "flag harus disisipkan: {out:.120}");
    assert!(out.get("text").is_none(), "tidak boleh jadi wrapper");
    assert!(out.get("f0").is_some() && out.get("f199").is_some(), "struktur utuh");
    assert!(
        serde_json::to_string(&out).unwrap().len() <= 100_000,
        "hasil akhir melewati cap konteks"
    );
}

#[test]
fn bulk_without_shrinkable_field_falls_back_to_marked_wrapper() {
    // Bulk non-string tidak bisa disusutkan per field: wrapper penanda
    // berisi teks bukan-JSON, berlabel total serialisasi asli.
    let result = json!({ "angka": (0..5_000).collect::<Vec<i64>>() });
    let serialized_len = serde_json::to_string(&result).unwrap().len();
    let wrapped = truncate_tool_result_for_context(result, 10_000);
    assert_eq!(wrapped["truncated"], json!(true));
    let text = wrapped["text"].as_str().expect("wrapper harus berisi teks");
    assert!(text.contains("bukan JSON utuh"), "penanda hilang: {:.120}", text);
    assert!(serde_json::from_str::<serde_json::Value>(text).is_err());
    let (shown, total, dropped, _) = parse_truncation_label(text);
    assert_eq!(total, serialized_len);
    assert_eq!(shown + dropped, total);
    assert!(serde_json::to_string(&wrapped).unwrap().len() <= 10_000);
}

#[test]
fn tool_result_text_truncation_respects_utf8_and_byte_label() {
    let input = "é".repeat(10_000); // 20_000 byte, 10_000 karakter
    let out = truncate_tool_result_text(&input, 1_000);
    assert!(out.len() <= 1_000);
    let (shown, total, dropped, label_len) = parse_truncation_label(&out);
    assert_eq!(total, 20_000, "label harus byte asli, bukan karakter");
    assert_eq!(shown + dropped, total);
    assert_eq!(shown, out.len() - label_len - 2);
    assert_eq!(shown % 2, 0, "karakter 2-byte tidak boleh terbelah");
}

#[tokio::test]
async fn shell_output_over_buffer_labels_true_total_and_keeps_tail() {
    // Output jauh di atas 2x batas tampil: total pada label adalah
    // byte asli seluruh output (bukan berhenti di ukuran buffer) dan
    // ekor output tetap terlihat.
    let out = RunShell
        .execute(&json!({
            "command": "printf HEAD; head -c 100000 /dev/zero | tr '\\0' x; printf TAIL"
        }))
        .await
        .unwrap();
    let stdout = out["stdout"].as_str().unwrap();
    assert!(stdout.len() <= 20_000, "{} byte", stdout.len());
    assert!(stdout.starts_with("HEAD"), "{:.80}", stdout);
    assert!(stdout.ends_with("TAIL"), "ekor hilang: {:.80}", stdout);
    let (shown, total, dropped, _) = parse_truncation_label(stdout);
    assert_eq!(total, 100_008);
    assert_eq!(shown + dropped, total);
}

#[test]
fn binary_head_tail_label_counts_raw_bytes_not_lossy() {
    // Tiap 0xFF invalid menjadi U+FFFD 3 byte teks tapi mewakili
    // 1 byte mentah: A pada label harus jumlah byte mentah tampil
    // (= jumlah karakter pengganti), bukan panjang string lossy.
    let head = vec![0xFFu8; 5_000];
    let tail = vec![0xFFu8; 5_000];
    let out = truncate_head_tail_bytes(&head, &tail, 100_000, 1_000);
    assert!(out.len() <= 1_000, "{} byte", out.len());
    let (shown, total, dropped, label_len) = parse_truncation_label(&out);
    assert_eq!(total, 100_000);
    assert_eq!(shown + dropped, total);
    let replacements = out.matches('\u{fffd}').count();
    assert_eq!(shown, replacements, "A harus byte mentah terwakili");
    assert!(
        shown < out.len() - label_len - 2,
        "A tidak boleh sama dengan panjang teks lossy tampil"
    );
}

#[tokio::test]
async fn shell_binary_output_label_counts_raw_bytes() {
    // Output shell biner jauh di atas batas: label total byte mentah
    // asli dan A byte mentah terwakili, bukan ekspansi lossy.
    let out = RunShell
        .execute(&json!({
            "command": "printf HEAD; head -c 100000 /dev/zero | tr '\\0' '\\377'; printf TAIL"
        }))
        .await
        .unwrap();
    let stdout = out["stdout"].as_str().unwrap();
    assert!(stdout.len() <= 20_000, "{} byte", stdout.len());
    assert!(stdout.starts_with("HEAD"));
    assert!(stdout.ends_with("TAIL"));
    let (shown, total, dropped, label_len) = parse_truncation_label(stdout);
    assert_eq!(total, 100_008);
    assert_eq!(shown + dropped, total);
    // HEAD+TAIL 8 byte mentah + 1 byte per karakter pengganti.
    assert_eq!(shown, 8 + stdout.matches('\u{fffd}').count());
    assert!(shown < stdout.len() - label_len - 2);
}

#[tokio::test]
async fn shell_background_child_holding_pipe_does_not_hang_result() {
    // Pemimpin selesai seketika, anak latar memegang pipa 30 detik:
    // hasil harus kembali sesudah grace join (2 dtk), anak latar mati
    // bersama grupnya, dan peristiwa itu ber-receipt guard di stderr.
    let dir = std::env::temp_dir().join(format!(
        "oopbot-pipe-join-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let pid_file = dir.join("bg.pid");
    let start = std::time::Instant::now();
    let out = RunShell
        .execute(&json!({
            "command": format!("sleep 30 & echo $! > {}; echo hi", pid_file.display())
        }))
        .await
        .unwrap();
    assert!(
        start.elapsed() < std::time::Duration::from_secs(10),
        "join pipa menggantung hasil: {:?}",
        start.elapsed()
    );
    assert_eq!(out["stdout"].as_str().unwrap().trim(), "hi");
    let stderr = out["stderr"].as_str().unwrap();
    assert!(
        stderr.contains("guard: pipe tool=run_shell batas=2s sebab=pipa-tidak-tutup"),
        "receipt pipe hilang: {stderr}"
    );
    #[cfg(unix)]
    {
        let bg_pid: u32 = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let mut dead = false;
        for _ in 0..50 {
            // SAFETY: sinyal 0 hanya memeriksa eksistensi.
            if unsafe { libc::kill(bg_pid as libc::pid_t, 0) } != 0 {
                dead = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(dead, "anak latar {bg_pid} tertinggal hidup");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn shell_write_read_list_roundtrip() {
    let dir = std::env::temp_dir().join(format!("oopbot-test-{}", std::process::id()));
    let file = dir.join("sub/hello.txt");
    let file_s = file.to_string_lossy().to_string();

    let w = WriteFile
        .execute(&json!({ "path": file_s, "content": "halo" }))
        .await
        .unwrap();
    assert_eq!(w["bytes_written"], 4);

    let r = ReadFile.execute(&json!({ "path": file_s })).await.unwrap();
    assert_eq!(r["content"], "halo");

    let l = ListDir
        .execute(&json!({ "path": dir.to_string_lossy() }))
        .await
        .unwrap();
    assert_eq!(l["entries"][0]["name"], "sub");
    assert_eq!(l["entries"][0]["type"], "dir");

    let s = RunShell
        .execute(&json!({ "command": format!("cat '{}'; echo err >&2; exit 3", file_s) }))
        .await
        .unwrap();
    assert_eq!(s["exit_code"], 3);
    assert_eq!(s["stdout"], "halo");
    assert_eq!(s["stderr"], "err\n");

    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn shell_timeout() {
    let err = RunShell
        .execute(&json!({ "command": "sleep 5", "timeout_secs": 1 }))
        .await
        .unwrap_err();
    assert!(err.contains("timeout"));
}

#[test]
fn shell_timeout_secs_rejects_invalid_and_defaults_when_absent() {
    assert_eq!(shell_timeout_secs(&json!({})).unwrap(), 60);
    assert_eq!(
        shell_timeout_secs(&json!({ "timeout_secs": 1 })).unwrap(),
        1
    );
    assert_eq!(
        shell_timeout_secs(&json!({ "timeout_secs": 600 })).unwrap(),
        600
    );
    for invalid in [
        json!(0),
        json!(601),
        json!(-1),
        json!(1.5),
        json!("120"),
        json!(null),
        json!(true),
    ] {
        let err = shell_timeout_secs(&json!({ "timeout_secs": invalid })).unwrap_err();
        assert!(err.contains("timeout_secs"), "tanpa nama parameter: {err}");
        assert!(err.contains("background_start"), "tanpa petunjuk: {err}");
    }
}

#[tokio::test]
async fn shell_rejects_invalid_timeout_without_running() {
    let err = RunShell
        .execute(&json!({ "command": "echo tidak-boleh-jalan", "timeout_secs": "abc" }))
        .await
        .unwrap_err();
    assert!(err.contains("tidak valid"), "bukan penolakan invalid: {err}");
}

#[tokio::test]
async fn shell_timeout_keeps_partial_output_and_teaches() {
    let err = RunShell
        .execute(&json!({
            "command": "echo sebelum-timeout; echo galat-parsial >&2; sleep 5",
            "timeout_secs": 1
        }))
        .await
        .unwrap_err();
    assert!(err.contains("sebelum-timeout"), "stdout parsial hilang: {err}");
    assert!(err.contains("galat-parsial"), "stderr parsial hilang: {err}");
    assert!(err.contains("timeout_secs"), "tanpa petunjuk timeout: {err}");
    assert!(
        err.contains("background_start"),
        "tanpa petunjuk background: {err}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn shell_timeout_kills_grandchildren() {
    let marker = std::env::temp_dir().join(format!("oopbot-orphan-{}", std::process::id()));
    let _ = std::fs::remove_file(&marker);
    let err = RunShell
        .execute(&json!({
            "command": format!("(sleep 2; touch '{}') & sleep 5", marker.display()),
            "timeout_secs": 1
        }))
        .await
        .unwrap_err();
    assert!(err.contains("timeout"));
    tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
    assert!(
        !marker.exists(),
        "cucu proses yatim tetap jalan sesudah timeout"
    );
}

#[test]
fn test_is_dangerous_shell_command_safe_cases() {
    let safe_cmds = [
        "ls -la",
        "cat src/main.rs",
        "cargo test --locked",
        "cargo check",
        "git status",
        "git diff",
        "git log -n 5",
        "git branch",
        "git checkout main",
        "git add .",
        "git commit -m 'feat: something'",
        "git push origin main",
        "mkdir -p src/new_dir",
        "echo 'hello world' > file.txt",
        "echo 'log' > /dev/null 2>&1",
        "python3 script.py",
        "npm run build",
        "chmod 755 run.sh",
        "dd if=/dev/zero of=test.img bs=1M count=10",
    ];

    let shell_tool = RunShell;
    for cmd in safe_cmds {
        assert!(
            !is_dangerous_shell_command(cmd),
            "Perintah seharusnya aman (otonom): {}",
            cmd
        );
        assert!(
            !shell_tool.requires_confirmation_for_args(&json!({ "command": cmd })),
            "Tool RunShell seharusnya tidak meminta konfirmasi: {}",
            cmd
        );
    }
}

#[test]
fn test_is_dangerous_shell_command_dangerous_cases() {
    let dangerous_cmds = [
        "rm -rf /tmp/test",
        "rm -r target",
        "rm -rf /",
        "rm -f /",
        "rm *",
        "rmdir old_dir",
        "git reset --hard HEAD~1",
        "git clean -fd",
        "git clean -f",
        "git push --force origin main",
        "git push -f",
        "git push origin +feature",
        "git branch -D old_branch",
        "reboot",
        "shutdown -h now",
        "poweroff",
        "halt",
        "init 0",
        "init 6",
        "mkfs.ext4 /dev/sdb1",
        "fdisk /dev/sda",
        "parted /dev/sda",
        "wipefs -a /dev/sda",
        "shred -u secret.txt",
        "dd if=/dev/zero of=/dev/sda",
        ":(){ :|:& };:",
        "chmod -R 777 /",
        "chmod -R 777 /system",
        "chown -R root /",
        "fastboot flash boot boot.img",
        "echo test > /dev/sda",
        "cargo build && rm -rf /tmp/build",
        "time rm -rf /tmp/build",
        "cat ~/.oopbot/auth.json",
        "rm ~/.oopbot/sessions/chat.jsonl",
        "cat ~/.oopbot/system/auth.json",
        "echo x > ~/.oopbot/system/extensions/ext/index.js",
        "cat ~/.oopbot/data/results/scope/r.json",
        "cat ../data/results/r.json",
    ];

    let shell_tool = RunShell;
    for cmd in dangerous_cmds {
        assert!(
            is_dangerous_shell_command(cmd),
            "Perintah seharusnya berbahaya (minta izin): {}",
            cmd
        );
        assert!(
            shell_tool.requires_confirmation_for_args(&json!({ "command": cmd })),
            "Tool RunShell seharusnya meminta konfirmasi: {}",
            cmd
        );
    }
}

#[test]
fn resolve_command_shell_prefers_termux_bash_and_falls_back_cleanly() {
    // 1. Termux normal: ignores non-bash $SHELL (e.g. zsh) and selects $PREFIX/bin/bash
    let picked = resolve_command_shell_with(
        None,
        Some("/data/data/com.termux/files/usr/bin/zsh"),
        Some("/data/data/com.termux/files/usr"),
        Some("/data/data/com.termux/files/usr/bin:/system/bin"),
        |p| {
            matches!(
                p,
                "/data/data/com.termux/files/usr/bin/zsh"
                    | "/data/data/com.termux/files/usr/bin/bash"
                    | "/data/data/com.termux/files/usr/bin/sh"
            )
        },
    );
    assert_eq!(picked, "/data/data/com.termux/files/usr/bin/bash");

    // 2. Termux stripped env without PREFIX still finds /data/data/com.termux/files/usr/bin/bash
    let picked_no_prefix = resolve_command_shell_with(
        None,
        None,
        None,
        None,
        |p| p == TERMUX_DEFAULT_BASH || p == "/bin/sh",
    );
    assert_eq!(picked_no_prefix, TERMUX_DEFAULT_BASH);

    // 3. Explicit OOPBOT_SHELL override wins when valid
    let override_sh = resolve_command_shell_with(
        Some("/custom/bin/bash"),
        None,
        Some("/data/data/com.termux/files/usr"),
        None,
        |p| p == "/custom/bin/bash" || p == TERMUX_DEFAULT_BASH,
    );
    assert_eq!(override_sh, "/custom/bin/bash");

    // 4. Standard Linux /bin/bash
    let linux_bash = resolve_command_shell_with(
        None,
        Some("/bin/sh"),
        None,
        Some("/usr/local/bin:/usr/bin:/bin"),
        |p| p == "/bin/bash" || p == "/bin/sh",
    );
    assert_eq!(linux_bash, "/bin/bash");

    // 5. Fallback to sh when bash does not exist anywhere
    let fallback_sh = resolve_command_shell_with(
        None,
        None,
        None,
        Some("/bin"),
        |p| p == "/bin/sh",
    );
    assert_eq!(fallback_sh, "/bin/sh");
}

#[tokio::test]
async fn run_shell_supports_bash_builtins_time_history_and_arrays() {
    let res = RunShell
        .execute(&json!({
            "command": "set -o pipefail; arr=(alpha beta); [[ ${arr[1]} == beta ]] && history >/dev/null && time echo OK:{1..2} \"${arr[*]}\""
        }))
        .await
        .unwrap();
    assert_eq!(res["exit_code"], 0, "stderr: {}", res["stderr"]);
    assert_eq!(res["stdout"], "OK:1 OK:2 alpha beta\n");
    let stderr = res["stderr"].as_str().unwrap_or("");
    assert!(
        stderr.contains("real"),
        "expected `time` builtin timing in stderr, got: {}",
        stderr
    );

    let desc = RunShell.description();
    assert!(
        desc.contains("bash -c") && desc.contains("pkg install"),
        "RunShell description should state bash execution and Termux pkg hint: {desc}"
    );
}

// ---------------------------------------------------------------------------
// edit_file tests
// ---------------------------------------------------------------------------

struct TempEditDir(std::path::PathBuf);

impl TempEditDir {
    fn new(tag: &str) -> Self {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "oopbot-edit-test-{}-{}-{}",
            tag,
            std::process::id(),
            seq
        ));
        std::fs::create_dir_all(&dir).expect("create temp edit test dir");
        Self(dir)
    }

    fn path(&self, rel: &str) -> std::path::PathBuf {
        self.0.join(rel)
    }
}

impl Drop for TempEditDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn edit_file_registry_confirmation_and_preview() {
    let reg = ToolRegistry::with_defaults();
    let tool = reg.get("edit_file").expect("edit_file registered in defaults");
    assert!(tool.requires_confirmation());
    assert!(tool.requires_confirmation_for_args(&json!({})));

    let preview_ok = tool.preview(&json!({
        "path": "src/main.rs",
        "edits": [
            { "oldText": "a\nb", "newText": "a\nb\nc" },
            { "oldText": "x\ny", "newText": "z\nw\nv" }
        ]
    }));
    assert_eq!(preview_ok, "edit src/main.rs (2 blok, -4/+6 baris)");

    // Malformed / empty args must never panic
    assert_eq!(tool.preview(&json!({})), "edit ?");
    assert_eq!(tool.preview(&json!({ "path": "foo.rs" })), "edit foo.rs");
    assert_eq!(
        tool.preview(&json!({ "path": "foo.rs", "edits": "not-json" })),
        "edit foo.rs"
    );
}

#[tokio::test]
async fn edit_file_single_edit_happy_path_and_diff_contract() {
    let tmp = TempEditDir::new("single");
    let file = tmp.path("sample.rs");
    std::fs::write(&file, "line 1\nline 2\nline 3\nline 4\nline 5\n").unwrap();

    let res = EditFile
        .execute(&json!({
            "path": file.to_string_lossy(),
            "edits": [{
                "oldText": "line 2\nline 3\nline 4",
                "newText": "line 2\nline 3 modified\nline 3 extra\nline 4"
            }]
        }))
        .await
        .unwrap();

    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "line 1\nline 2\nline 3 modified\nline 3 extra\nline 4\nline 5\n"
    );
    assert_eq!(res["edits_applied"], 1);
    assert_eq!(res["lines_added"], 2);
    assert_eq!(res["lines_removed"], 1);
    assert_eq!(res["first_changed_line"], 3);
    assert_eq!(res["details"]["firstChangedLine"], 3);

    let diff = res["details"]["diff"].as_str().unwrap();
    // StepFigure.kt contract: no --- / +++ headers, exact +/- counts, common prefix/suffix are context
    let mut plus_count = 0usize;
    let mut minus_count = 0usize;
    for line in diff.lines() {
        assert!(!line.starts_with("---"), "unexpected header: {line}");
        assert!(!line.starts_with("+++"), "unexpected header: {line}");
        if line.starts_with('+') {
            plus_count += 1;
        } else if line.starts_with('-') {
            minus_count += 1;
        }
    }
    assert_eq!(plus_count, 2, "diff:\n{diff}");
    assert_eq!(minus_count, 1, "diff:\n{diff}");
    assert!(diff.contains("  2 line 2"), "common prefix must be context:\n{diff}");
    assert!(diff.contains("  5 line 4"), "common suffix must be context:\n{diff}");
}

#[tokio::test]
async fn edit_file_multi_edit_unsorted_and_hunk_elision() {
    let tmp = TempEditDir::new("multi");
    let file = tmp.path("long.txt");
    let original: String = (1..=60).map(|i| format!("row_{i:02}\n")).collect();
    std::fs::write(&file, &original).unwrap();

    // Unsorted order: line 50 first, then line 5, then line 25
    let res = EditFile
        .execute(&json!({
            "path": file.to_string_lossy(),
            "edits": [
                { "oldText": "row_50", "newText": "ROW_50_NEW" },
                { "oldText": "row_05", "newText": "ROW_05_A\nROW_05_B" },
                { "oldText": "row_25\n", "newText": "" }
            ]
        }))
        .await
        .unwrap();

    let updated = std::fs::read_to_string(&file).unwrap();
    assert!(updated.contains("row_04\nROW_05_A\nROW_05_B\nrow_06\n"));
    assert!(!updated.contains("row_25\n"));
    assert!(updated.contains("row_24\nrow_26\n"));
    assert!(updated.contains("row_49\nROW_50_NEW\nrow_51\n"));
    assert_eq!(res["edits_applied"], 3);
    assert_eq!(res["lines_added"], 3);
    assert_eq!(res["lines_removed"], 3);
    assert_eq!(res["first_changed_line"], 5);

    let diff = res["details"]["diff"].as_str().unwrap();
    assert!(diff.contains("     ..."), "expected elision between distant hunks:\n{diff}");
    assert_eq!(diff.lines().filter(|l| l.starts_with('+')).count(), 3);
    assert_eq!(diff.lines().filter(|l| l.starts_with('-')).count(), 3);
}

#[tokio::test]
async fn edit_file_input_variations_and_deletion() {
    let tmp = TempEditDir::new("variations");
    let file = tmp.path("var.txt");
    std::fs::write(&file, "alpha\nbeta\ngamma\ndelta\n").unwrap();

    // 1. Legacy top-level oldText / newText
    EditFile
        .execute(&json!({
            "path": file.to_string_lossy(),
            "oldText": "alpha",
            "newText": "ALPHA"
        }))
        .await
        .unwrap();
    assert!(std::fs::read_to_string(&file).unwrap().starts_with("ALPHA\n"));

    // 2. Single object in `edits`
    EditFile
        .execute(&json!({
            "path": file.to_string_lossy(),
            "edits": { "oldText": "beta", "newText": "BETA" }
        }))
        .await
        .unwrap();
    assert!(std::fs::read_to_string(&file).unwrap().contains("BETA\n"));

    // 3. JSON-stringified array in `edits` + deletion (newText: "")
    let stringified = json!([
        { "oldText": "gamma\n", "newText": "" },
        { "oldText": "delta", "newText": "DELTA" }
    ])
    .to_string();
    let res = EditFile
        .execute(&json!({
            "path": file.to_string_lossy(),
            "edits": stringified
        }))
        .await
        .unwrap();
    assert_eq!(res["edits_applied"], 2);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "ALPHA\nBETA\nDELTA\n");

    // 4. Ambiguous combination of `edits` + legacy top-level rejected
    let err = EditFile
        .execute(&json!({
            "path": file.to_string_lossy(),
            "edits": [{ "oldText": "ALPHA", "newText": "a" }],
            "oldText": "BETA",
            "newText": "b"
        }))
        .await
        .unwrap_err();
    assert!(err.contains("ambigu"));
}

#[tokio::test]
async fn edit_file_errors_are_atomic_and_informative() {
    let tmp = TempEditDir::new("errors");

    // 1. Missing file guides to write_file
    let missing = tmp.path("nope.txt");
    let err = EditFile
        .execute(&json!({
            "path": missing.to_string_lossy(),
            "edits": [{ "oldText": "a", "newText": "b" }]
        }))
        .await
        .unwrap_err();
    assert!(err.contains("write_file"), "err: {err}");

    // 2. Directory target rejected
    let err = EditFile
        .execute(&json!({
            "path": tmp.0.to_string_lossy(),
            "edits": [{ "oldText": "a", "newText": "b" }]
        }))
        .await
        .unwrap_err();
    assert!(err.contains("direktori"), "err: {err}");

    // Prepare file for failure-atomicity checks
    let file = tmp.path("atomic.txt");
    let initial = "one\ndup\ntwo\ndup\nthree\ndup\n";
    std::fs::write(&file, initial).unwrap();
    let initial_mtime = std::fs::metadata(&file).unwrap().modified().unwrap();

    // 3. oldText not found
    let err = EditFile
        .execute(&json!({
            "path": file.to_string_lossy(),
            "edits": [{ "oldText": "missing_needle", "newText": "x" }]
        }))
        .await
        .unwrap_err();
    assert!(err.contains("tidak ditemukan"), "err: {err}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), initial);

    // 4. Ambiguous match (>1) lists line numbers
    let err = EditFile
        .execute(&json!({
            "path": file.to_string_lossy(),
            "edits": [{ "oldText": "dup", "newText": "unique" }]
        }))
        .await
        .unwrap_err();
    assert!(err.contains("ambigu"), "err: {err}");
    assert!(err.contains("3 kecocokan"), "err: {err}");
    assert!(err.contains("2, 4, 6"), "err: {err}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), initial);

    // 5. All-or-nothing: block #1 valid, block #2 missing -> block #1 must NOT be written
    let err = EditFile
        .execute(&json!({
            "path": file.to_string_lossy(),
            "edits": [
                { "oldText": "one", "newText": "ONE" },
                { "oldText": "nonexistent", "newText": "X" }
            ]
        }))
        .await
        .unwrap_err();
    assert!(err.contains("#2"), "err: {err}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), initial);

    // 6. Overlapping edits rejected, file untouched
    let err = EditFile
        .execute(&json!({
            "path": file.to_string_lossy(),
            "edits": [
                { "oldText": "one\ndup\ntwo", "newText": "A" },
                { "oldText": "two\ndup\nthree", "newText": "B" }
            ]
        }))
        .await
        .unwrap_err();
    assert!(err.contains("tumpang tindih"), "err: {err}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), initial);

    // 7. Empty oldText, empty edits, and no-op rejected without changing mtime
    for bad_args in [
        json!({ "path": file.to_string_lossy(), "edits": [] }),
        json!({ "path": file.to_string_lossy(), "edits": [{ "oldText": "", "newText": "x" }] }),
        json!({ "path": file.to_string_lossy(), "edits": [{ "oldText": "one", "newText": "one" }] }),
    ] {
        assert!(EditFile.execute(&bad_args).await.is_err());
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), initial);
    assert_eq!(
        std::fs::metadata(&file).unwrap().modified().unwrap(),
        initial_mtime
    );

    // 8. Binary file (NUL byte) rejected
    let bin_file = tmp.path("bin.dat");
    let bin_bytes = b"hello\0world";
    std::fs::write(&bin_file, bin_bytes).unwrap();
    let err = EditFile
        .execute(&json!({
            "path": bin_file.to_string_lossy(),
            "edits": [{ "oldText": "hello", "newText": "hi" }]
        }))
        .await
        .unwrap_err();
    assert!(err.contains("biner"), "err: {err}");
    assert_eq!(std::fs::read(&bin_file).unwrap(), bin_bytes);

    // 9. Invalid UTF-8 rejected without corrupting file
    let bad_utf8 = tmp.path("bad_utf8.txt");
    let raw_bad = vec![0x61, 0x62, 0xFF, 0xFE, 0x0A];
    std::fs::write(&bad_utf8, &raw_bad).unwrap();
    let err = EditFile
        .execute(&json!({
            "path": bad_utf8.to_string_lossy(),
            "edits": [{ "oldText": "ab", "newText": "cd" }]
        }))
        .await
        .unwrap_err();
    assert!(err.contains("UTF-8"), "err: {err}");
    assert_eq!(std::fs::read(&bad_utf8).unwrap(), raw_bad);

    // 10. File exceeding MAX_EDIT_BYTES rejected
    let huge = tmp.path("huge.txt");
    std::fs::write(&huge, vec![b'a'; super::fs::MAX_EDIT_BYTES + 1]).unwrap();
    let err = EditFile
        .execute(&json!({
            "path": huge.to_string_lossy(),
            "edits": [{ "oldText": "aaa", "newText": "bbb" }]
        }))
        .await
        .unwrap_err();
    assert!(err.contains("terlalu besar"), "err: {err}");
}

#[tokio::test]
async fn edit_file_preserves_crlf_bom_and_trailing_ws_fallback() {
    let tmp = TempEditDir::new("crlf_bom_ws");

    // 1. CRLF + UTF-8 BOM preserved when edited with LF args
    let crlf_bom = tmp.path("win.txt");
    let orig = "\u{FEFF}first\r\nsecond\r\nthird\r\n";
    std::fs::write(&crlf_bom, orig.as_bytes()).unwrap();

    EditFile
        .execute(&json!({
            "path": crlf_bom.to_string_lossy(),
            "edits": [{ "oldText": "second\nthird", "newText": "SECOND\nTHIRD" }]
        }))
        .await
        .unwrap();

    let after = std::fs::read_to_string(&crlf_bom).unwrap();
    assert_eq!(after, "\u{FEFF}first\r\nSECOND\r\nTHIRD\r\n");

    // 2. Stage-2 trailing-whitespace fallback succeeds when unique
    let ws_file = tmp.path("ws.txt");
    std::fs::write(&ws_file, "fn main() {   \n    let x = 1;\t \n}\n").unwrap();

    EditFile
        .execute(&json!({
            "path": ws_file.to_string_lossy(),
            "edits": [{
                "oldText": "fn main() {\n    let x = 1;",
                "newText": "fn main() {\n    let x = 42;"
            }]
        }))
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(&ws_file).unwrap(),
        "fn main() {\n    let x = 42;\n}\n"
    );

    // 3. Stage-2 fallback still fails when ambiguous
    let ws_ambig = tmp.path("ws_ambig.txt");
    std::fs::write(&ws_ambig, "dup  \nmid\ndup\t\n").unwrap();
    let err = EditFile
        .execute(&json!({
            "path": ws_ambig.to_string_lossy(),
            "edits": [{ "oldText": "dup", "newText": "one" }]
        }))
        .await
        .unwrap_err();
    assert!(err.contains("ambigu"), "err: {err}");
    assert!(err.contains("1, 3"), "err: {err}");
}

#[cfg(unix)]
#[tokio::test]
async fn edit_file_preserves_permissions_and_follows_symlink() {
    use std::os::unix::fs::{symlink, PermissionsExt};

    let tmp = TempEditDir::new("meta_sym");
    let target = tmp.path("script.sh");
    std::fs::write(&target, "#!/bin/sh\necho old\n").unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();

    let link = tmp.path("link.sh");
    symlink(&target, &link).unwrap();

    EditFile
        .execute(&json!({
            "path": link.to_string_lossy(),
            "edits": [{ "oldText": "echo old", "newText": "echo new" }]
        }))
        .await
        .unwrap();

    // Symlink remains a symlink, target content updated, executable mode preserved
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "#!/bin/sh\necho new\n");
    let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o755);
}

#[tokio::test]
async fn edit_file_diff_truncation_keeps_step_figure_safe_footer() {
    let tmp = TempEditDir::new("diff_trunc");
    let file = tmp.path("big.txt");
    let old_block: String = (1..=600)
        .map(|i| format!("old_line_{i:04}_padding_text_for_diff_size_check\n"))
        .collect();
    let new_block: String = (1..=600)
        .map(|i| format!("new_line_{i:04}_padding_text_for_diff_size_check\n"))
        .collect();
    std::fs::write(&file, &old_block).unwrap();

    let res = EditFile
        .execute(&json!({
            "path": file.to_string_lossy(),
            "edits": [{ "oldText": old_block, "newText": new_block }]
        }))
        .await
        .unwrap();

    assert_eq!(res["lines_added"], 600);
    assert_eq!(res["lines_removed"], 600);
    assert_eq!(res["details"]["linesAdded"], 600);
    assert_eq!(res["details"]["linesRemoved"], 600);
    let diff = res["details"]["diff"].as_str().unwrap();
    assert!(diff.len() <= 32_768);
    assert!(diff.ends_with("     ... (diff dipotong)"));
    assert!(diff.lines().last().unwrap().starts_with(' '));
}

#[tokio::test]
async fn edit_file_preserves_individual_line_endings_in_mixed_crlf_lf_files() {
    let tmp = TempEditDir::new("mixed_eol");
    let file = tmp.path("mixed.txt");
    // Line 1: CRLF, Line 2: LF, Line 3: CRLF, Line 4: LF
    std::fs::write(&file, b"crlf_one\r\nlf_two\ncrlf_three\r\nlf_four\n").unwrap();

    // Editing an LF line must NOT rewrite untouched CRLF lines (and keeps LF on edited lines)
    EditFile
        .execute(&json!({
            "path": file.to_string_lossy(),
            "edits": [{ "oldText": "lf_two", "newText": "lf_two_a\nlf_two_b" }]
        }))
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(&file).unwrap(),
        b"crlf_one\r\nlf_two_a\nlf_two_b\ncrlf_three\r\nlf_four\n"
    );

    // Editing a CRLF line must NOT rewrite untouched LF lines (and uses CRLF on edited lines)
    EditFile
        .execute(&json!({
            "path": file.to_string_lossy(),
            "edits": [{ "oldText": "crlf_three", "newText": "crlf_3a\ncrlf_3b" }]
        }))
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(&file).unwrap(),
        b"crlf_one\r\nlf_two_a\nlf_two_b\ncrlf_3a\r\ncrlf_3b\r\nlf_four\n"
    );

    // One multi-line edit spanning both CRLF and LF lines must preserve each line's original delimiter
    let span_file = tmp.path("mixed_span.txt");
    std::fs::write(&span_file, b"a\r\nb\nc\r\n").unwrap();
    EditFile
        .execute(&json!({
            "path": span_file.to_string_lossy(),
            "edits": [{ "oldText": "a\nb\nc", "newText": "a\nB\nc" }]
        }))
        .await
        .unwrap();
    assert_eq!(std::fs::read(&span_file).unwrap(), b"a\r\nB\nc\r\n");
}

#[cfg(unix)]
#[tokio::test]
async fn edit_file_rejects_non_regular_files_and_preserves_0600_secrets() {
    use std::os::unix::fs::PermissionsExt;

    // Non-regular device file (/dev/zero) must be rejected immediately without hanging/OOM
    if std::path::Path::new("/dev/zero").exists() {
        let err = EditFile
            .execute(&json!({
                "path": "/dev/zero",
                "edits": [{ "oldText": "a", "newText": "b" }]
            }))
            .await
            .unwrap_err();
        assert!(err.contains("file reguler"), "err: {err}");
    }

    // Secret file with 0o600 retains 0o600 after edit
    let tmp = TempEditDir::new("secret_0600");
    let secret = tmp.path(".env");
    std::fs::write(&secret, "API_KEY=old_secret\n").unwrap();
    std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o600)).unwrap();

    EditFile
        .execute(&json!({
            "path": secret.to_string_lossy(),
            "edits": [{ "oldText": "old_secret", "newText": "new_secret" }]
        }))
        .await
        .unwrap();

    assert_eq!(std::fs::read_to_string(&secret).unwrap(), "API_KEY=new_secret\n");
    let mode = std::fs::metadata(&secret).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

#[tokio::test]
async fn read_file_supports_line_range_and_offset_limit_aliases() {
    let tmp = TempEditDir::new("read_range");
    let file = tmp.path("lines.txt");
    std::fs::write(&file, "line1\nline2\nline3\nline4\nline5\n").unwrap();
    let path_s = file.to_string_lossy().to_string();

    // 1. Full read stays backwards-compatible and exposes total_lines & truncated
    let full = ReadFile.execute(&json!({ "path": path_s })).await.unwrap();
    assert_eq!(full["content"], "line1\nline2\nline3\nline4\nline5\n");
    assert_eq!(full["total_lines"], 5);
    assert_eq!(full["truncated"], false);
    assert!(full.get("start_line").is_none());

    // 2. 1-indexed inclusive start_line / end_line
    let slice = ReadFile
        .execute(&json!({ "path": path_s, "start_line": 2, "end_line": 4 }))
        .await
        .unwrap();
    assert_eq!(slice["content"], "line2\nline3\nline4\n");
    assert_eq!(slice["start_line"], 2);
    assert_eq!(slice["end_line"], 4);
    assert_eq!(slice["total_lines"], 5);
    assert_eq!(slice["truncated"], false);
    assert_eq!(
        ReadFile.preview(&json!({ "path": "lines.txt", "start_line": 2, "end_line": 4 })),
        "lines.txt:2-4"
    );

    // 3. Tolerant offset / limit aliases
    let aliased = ReadFile
        .execute(&json!({ "path": path_s, "offset": 3, "limit": 2 }))
        .await
        .unwrap();
    assert_eq!(aliased["content"], "line3\nline4\n");
    assert_eq!(aliased["start_line"], 3);
    assert_eq!(aliased["end_line"], 4);

    // 4. Past EOF returns empty slice cleanly
    let past_eof = ReadFile
        .execute(&json!({ "path": path_s, "start_line": 10, "end_line": 20 }))
        .await
        .unwrap();
    assert_eq!(past_eof["content"], "");
    assert_eq!(past_eof["start_line"], 10);
    assert_eq!(past_eof["end_line"], 0);
    assert_eq!(past_eof["total_lines"], 5);

    // 5. Invalid bounds & conflicting aliases rejected
    for bad in [
        json!({ "path": path_s, "start_line": 0 }),
        json!({ "path": path_s, "start_line": 4, "end_line": 2 }),
        json!({ "path": path_s, "start_line": 2, "offset": 3 }),
        json!({ "path": path_s, "start_line": 2, "end_line": 4, "limit": 5 }),
    ] {
        assert!(ReadFile.execute(&bad).await.is_err(), "expected err for {bad}");
    }
}

#[tokio::test]
async fn edit_file_accepts_snake_case_and_string_aliases_and_rejects_conflicts() {
    let tmp = TempEditDir::new("edit_aliases");
    let file = tmp.path("alias.txt");
    std::fs::write(&file, "alpha\nbeta\ngamma\n").unwrap();
    let path_s = file.to_string_lossy().to_string();

    // 1. snake_case aliases inside edits[]
    EditFile
        .execute(&json!({
            "path": path_s,
            "edits": [{ "old_text": "alpha", "new_text": "ALPHA" }]
        }))
        .await
        .unwrap();
    assert!(std::fs::read_to_string(&file).unwrap().starts_with("ALPHA\n"));

    // 2. old_string / new_string inside edits[]
    EditFile
        .execute(&json!({
            "path": path_s,
            "edits": [{ "old_string": "beta", "new_string": "BETA" }]
        }))
        .await
        .unwrap();
    assert!(std::fs::read_to_string(&file).unwrap().contains("BETA\n"));

    // 3. Top-level old_string / new_string single-edit fallback
    EditFile
        .execute(&json!({
            "path": path_s,
            "old_string": "gamma",
            "new_string": "GAMMA"
        }))
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "ALPHA\nBETA\nGAMMA\n");

    // 4. Conflicting aliases within the same edit rejected
    let conflict = EditFile
        .execute(&json!({
            "path": path_s,
            "edits": [{ "oldText": "ALPHA", "old_text": "BETA", "newText": "x" }]
        }))
        .await
        .unwrap_err();
    assert!(conflict.contains("ambigu"), "err: {conflict}");
}

#[tokio::test]
async fn activate_skill_tool_enum_dedup_and_receipt() {
    let dir = std::env::temp_dir().join(format!("oopbot-activate-tool-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let home = dir.join(".oopbot");
    let ws = dir.join("ws");
    std::fs::create_dir_all(home.join("skills/rapi")).unwrap();
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(
        home.join("skills/rapi/SKILL.md"),
        "---\nname: rapi\ndescription: Merapikan catatan menjadi ringkasan\nallowed-tools: run_shell\n---\nLangkah rapi satu.\n",
    )
    .unwrap();
    let catalog = crate::common::skills::discover(&home, &ws);
    assert_eq!(catalog.skills.len(), 1, "{:?}", catalog.invalid);
    let activated = Arc::new(Mutex::new(Vec::new()));
    let tool = ActivateSkillTool::new(catalog.skills, Arc::clone(&activated));
    // Enum katalog: hanya nama sah.
    assert_eq!(tool.parameters()["properties"]["name"]["enum"], json!(["rapi"]));
    assert!(!tool.requires_confirmation());
    // Nama luar katalog ditolak jujur.
    assert!(tool.execute(&json!({"name": "tidak-ada"})).await.is_err());
    let first = tool.execute(&json!({"name": "rapi"})).await.unwrap();
    assert_eq!(first["already_active"], false);
    assert!(first["content"].as_str().unwrap().contains("Langkah rapi satu."));
    assert!(first["guard"].as_str().unwrap().contains("guard: skill aktif nama=rapi"));
    assert!(first["guard"].as_str().unwrap().contains("cara=tool"));
    // Kedua: dedup, badan tidak disuntik ulang, receipt dedup.
    let second = tool.execute(&json!({"name": "rapi"})).await.unwrap();
    assert_eq!(second["already_active"], true);
    assert!(!second["content"].as_str().unwrap().contains("Langkah rapi satu."));
    assert!(second["guard"].as_str().unwrap().contains("guard: skill dedup nama=rapi"));
    assert_eq!(activated.lock().unwrap().len(), 1);
}
