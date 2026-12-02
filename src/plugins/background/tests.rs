use super::*;
use crate::plugins::background::buffer::{OutputQuery, RingOutputBuffer};
use crate::tools::ToolRegistry;
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn setup_bg_tool() -> (BackgroundPlugin, ToolRegistry) {
    let plugin = BackgroundPlugin::new();
    let mut reg = ToolRegistry::new();
    plugin.register_tools(&mut reg);
    (plugin, reg)
}

fn is_pid_running(pid: &str) -> bool {
    let Ok(out) = std::process::Command::new("ps")
        .args(["-p", pid, "-o", "stat="])
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let stat = String::from_utf8_lossy(&out.stdout);
    let trimmed = stat.trim();
    !trimmed.is_empty() && !trimmed.starts_with('Z')
}

#[test]
fn ring_buffer_caps_memory_keeps_tail_and_respects_utf8_boundaries() {
    let mut buf = RingOutputBuffer::default();
    let chunk = "é".repeat(50_000); // 100.000 byte UTF-8 multibyte (> 64 KiB cap)
    buf.push_chunk(chunk.as_bytes());

    assert!(buf.is_truncated());
    assert_eq!(buf.total_bytes, 100_000);
    assert!(buf.window_start_byte() > 0);

    let rendered = buf.render_tail(512);
    assert!(rendered.contains("byte awal dipangkas"));
    assert!(rendered.contains("é"));
    assert!(!rendered.contains('\u{FFFD}'));
}

#[test]
fn incremental_cursor_since_byte_tail_lines_and_case_insensitive_filter() {
    let mut buf = RingOutputBuffer::default();
    buf.push_chunk(b"INFO boot\nWARN disk low\nerror: failed open\n");

    let first = buf.query(OutputQuery {
        since_byte: Some(0),
        tail_bytes: DEFAULT_OUTPUT_RETURN_BYTES,
        tail_lines: None,
        filter: None,
    });
    assert!(!first.cursor_reset);
    assert_eq!(first.next_byte, buf.total_bytes);
    assert!(first.text.contains("INFO boot"));

    // Polling ulang dengan cursor yang sama saat belum ada data baru -> kosong
    let empty_poll = buf.query(OutputQuery {
        since_byte: Some(first.next_byte),
        tail_bytes: DEFAULT_OUTPUT_RETURN_BYTES,
        tail_lines: None,
        filter: None,
    });
    assert_eq!(empty_poll.text, "");
    assert_eq!(empty_poll.next_byte, first.next_byte);
    assert!(!empty_poll.cursor_reset);

    // Tambah baris baru, baca inkremental -> hanya baris baru yang kembali
    buf.push_chunk(b"ERROR socket closed\nDEBUG ok\n");
    let delta = buf.query(OutputQuery {
        since_byte: Some(first.next_byte),
        tail_bytes: DEFAULT_OUTPUT_RETURN_BYTES,
        tail_lines: None,
        filter: None,
    });
    assert!(!delta.text.contains("INFO boot"));
    assert!(delta.text.contains("ERROR socket closed"));

    // Filter case-insensitive + tail_lines
    let filtered = buf.query(OutputQuery {
        since_byte: None,
        tail_bytes: DEFAULT_OUTPUT_RETURN_BYTES,
        tail_lines: Some(1),
        filter: Some("ERROR"),
    });
    assert!(filtered.text.contains("ERROR socket closed"));
    assert!(!filtered.text.contains("error: failed open"));

    // Simulasi buffer wrap jauh melampaui cursor lama -> cursor_reset = true
    let big = vec![b'x'; MAX_OUTPUT_BUFFER_BYTES + 1024];
    buf.push_chunk(&big);
    let wrapped = buf.query(OutputQuery {
        since_byte: Some(5),
        tail_bytes: 512,
        tail_lines: None,
        filter: None,
    });
    assert!(wrapped.cursor_reset);
    assert!(wrapped.truncated);
    assert!(wrapped.text.contains("cursor since_byte telah terlewati"));
}

#[tokio::test]
async fn reg011_background_kill_terminates_os_child_and_preserves_killed_status() {
    let (_plugin, reg) = setup_bg_tool();
    let bg_start = reg.get("background_start").unwrap();
    let bg_output = reg.get("background_output").unwrap();
    let bg_kill = reg.get("background_kill").unwrap();

    let start = bg_start
        .execute(&json!({ "command": "sleep 30" }))
        .await
        .unwrap();
    let id = start["id"].as_u64().unwrap();
    let pid = start["pid"].as_u64().expect("pid must be present") as i32;

    let kill_res = bg_kill.execute(&json!({ "id": id })).await.unwrap();
    assert_eq!(kill_res["status"], "killed");

    // Tunggu sebentar agar OS selesai mematikan & menuai child process
    let pid_str = pid.to_string();
    for _ in 0..40 {
        if !is_pid_running(&pid_str) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let out = bg_output.execute(&json!({ "id": id })).await.unwrap();
    assert_eq!(out["status"], "killed");

    // Pastikan proses OS benar-benar sudah berhenti (bukan masih aktif)
    assert!(
        !is_pid_running(&pid_str),
        "OS child process {} must not remain alive after kill",
        pid
    );
}

#[tokio::test]
async fn live_output_is_readable_while_running_and_kill_cleans_child_group() {
    let (_plugin, reg) = setup_bg_tool();
    let bg_start = reg.get("background_start").unwrap();
    let bg_output = reg.get("background_output").unwrap();
    let bg_list = reg.get("background_list").unwrap();
    let bg_kill = reg.get("background_kill").unwrap();

    let marker = format!(
        "/tmp/oopbot-bg-subproc-{}-{}.pid",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let cmd = format!(
        "echo LIVE_LINE_1; sleep 30 & echo $! > '{}'; wait",
        marker
    );
    let start = bg_start.execute(&json!({ "command": cmd })).await.unwrap();
    let id = start["id"].as_u64().unwrap();

    // Tunggu output live muncul dan file PID subprocess tercipta
    let mut live_seen = false;
    let mut sub_pid: Option<String> = None;
    for _ in 0..30 {
        let out = bg_output.execute(&json!({ "id": id })).await.unwrap();
        if out["output"]
            .as_str()
            .unwrap_or("")
            .contains("LIVE_LINE_1")
        {
            live_seen = true;
        }
        if let Ok(content) = std::fs::read_to_string(&marker) {
            let trimmed = content.trim().to_string();
            if !trimmed.is_empty() {
                sub_pid = Some(trimmed);
            }
        }
        if live_seen && sub_pid.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(live_seen, "Output harus bisa dibaca saat proses masih berjalan");
    let sub_pid = sub_pid.expect("subprocess pid marker harus tercipta");

    let list = bg_list.execute(&json!({})).await.unwrap();
    assert_eq!(list["active"], 1);

    bg_kill.execute(&json!({ "id": id })).await.unwrap();
    let _ = std::fs::remove_file(&marker);

    for _ in 0..40 {
        if !is_pid_running(&sub_pid) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        !is_pid_running(&sub_pid),
        "Subprocess turunan {} dalam process group juga harus ikut mati",
        sub_pid
    );
}

#[tokio::test]
async fn timeout_stops_long_running_process_and_clear_keeps_running_tasks() {
    let (_plugin, reg) = setup_bg_tool();
    let bg_start = reg.get("background_start").unwrap();
    let bg_output = reg.get("background_output").unwrap();
    let bg_list = reg.get("background_list").unwrap();
    let bg_kill = reg.get("background_kill").unwrap();

    let timed = bg_start
        .execute(&json!({ "command": "sleep 30", "timeout_secs": 1 }))
        .await
        .unwrap();
    let timed_id = timed["id"].as_u64().unwrap();

    let keeper = bg_start
        .execute(&json!({ "command": "sleep 30" }))
        .await
        .unwrap();
    let keeper_id = keeper["id"].as_u64().unwrap();

    // Gunakan `background_output` dengan `wait_timeout_secs` untuk menunggu task timeout selesai secara event-driven
    let waited = bg_output
        .execute(&json!({ "id": timed_id, "wait_timeout_secs": 5 }))
        .await
        .unwrap();
    assert_eq!(waited["status"], "timeout");
    assert_eq!(waited["wait_timed_out"], false);

    let cleared = bg_list
        .execute(&json!({ "clear_finished": true }))
        .await
        .unwrap();
    assert_eq!(cleared["removed"], 1);
    assert_eq!(cleared["remaining"], 1);

    let list = bg_list.execute(&json!({})).await.unwrap();
    assert_eq!(list["active"], 1);
    assert_eq!(list["tasks"][0]["id"], keeper_id);

    bg_kill.execute(&json!({ "id": keeper_id })).await.unwrap();
}

#[tokio::test]
async fn wait_returns_immediately_on_pattern_and_reports_wait_timed_out_without_killing() {
    let (_plugin, reg) = setup_bg_tool();
    let bg_start = reg.get("background_start").unwrap();
    let bg_output = reg.get("background_output").unwrap();
    let bg_kill = reg.get("background_kill").unwrap();

    let started = bg_start
        .execute(&json!({
            "label": "server-boot",
            "command": "echo BOOTING; sleep 0.15; echo READY_ON_8080; sleep 30"
        }))
        .await
        .unwrap();
    let id = started["id"].as_u64().unwrap();

    // Tunggu pattern READY_ON_8080 -> kembali saat proses masih running
    let matched_res = bg_output
        .execute(&json!({
            "id": id,
            "pattern": "READY_ON_8080",
            "wait_timeout_secs": 5
        }))
        .await
        .unwrap();
    assert_eq!(matched_res["matched"], true);
    assert_eq!(matched_res["wait_timed_out"], false);
    assert_eq!(matched_res["status"], "running");
    assert_eq!(matched_res["label"], "server-boot");

    // Tunggu pattern yang tidak pernah muncul -> wait_timed_out: true, tetapi proses tetap hidup
    let timed_out_wait = bg_output
        .execute(&json!({
            "id": id,
            "pattern": "NEVER_APPEARS",
            "wait_timeout_secs": 1
        }))
        .await
        .unwrap();
    assert_eq!(timed_out_wait["matched"], false);
    assert_eq!(timed_out_wait["wait_timed_out"], true);
    assert_eq!(timed_out_wait["status"], "running");

    bg_kill.execute(&json!({ "id": id })).await.unwrap();
}

#[tokio::test]
async fn start_supports_cwd_env_label_and_validates_inputs() {
    let (_plugin, reg) = setup_bg_tool();
    let bg_start = reg.get("background_start").unwrap();
    let bg_output = reg.get("background_output").unwrap();

    // Error jika cwd tidak ada
    let bad_cwd = bg_start
        .execute(&json!({
            "command": "pwd",
            "cwd": "/tmp/oopbot-nonexistent-dir-999999"
        }))
        .await;
    assert!(bad_cwd.is_err());

    // Error jika nama env mengandung '='
    let bad_env = bg_start
        .execute(&json!({
            "command": "echo hi",
            "env": { "BAD=KEY": "1" }
        }))
        .await;
    assert!(bad_env.is_err());

    let dir = std::env::temp_dir().join(format!("oopbot-bg-cwd-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dir_canonical = dir.canonicalize().unwrap();

    let started = bg_start
        .execute(&json!({
            "label": "env-cwd-check",
            "cwd": dir.to_string_lossy(),
            "env": { "OOPBOT_BG_TEST_VAR": "nilai_uji_42" },
            "command": "pwd; printf '%s\\n' \"$OOPBOT_BG_TEST_VAR\""
        }))
        .await
        .unwrap();
    let id = started["id"].as_u64().unwrap();
    assert_eq!(started["label"], "env-cwd-check");

    let waited = bg_output
        .execute(&json!({ "id": id, "wait_timeout_secs": 5 }))
        .await
        .unwrap();
    assert_eq!(waited["status"], "completed");
    let out_text = waited["output"].as_str().unwrap_or("");
    assert!(out_text.contains("nilai_uji_42"));
    assert!(out_text.contains(&dir_canonical.to_string_lossy().to_string()));

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn status_notifier_fires_when_task_finishes_naturally_and_shutdown_all_stops_active() {
    let (plugin, reg) = setup_bg_tool();
    let bg_start = reg.get("background_start").unwrap();
    let bg_output = reg.get("background_output").unwrap();

    let notifications = Arc::new(Mutex::new(Vec::<usize>::new()));
    let notif_clone = Arc::clone(&notifications);
    plugin.set_status_notifier(Arc::new(move |active| {
        notif_clone.lock().unwrap().push(active);
    }));

    let short = bg_start
        .execute(&json!({ "command": "echo done" }))
        .await
        .unwrap();
    let short_id = short["id"].as_u64().unwrap();

    let waited = bg_output
        .execute(&json!({ "id": short_id, "wait_timeout_secs": 5 }))
        .await
        .unwrap();
    assert_eq!(waited["status"], "completed");

    // Beri sedikit waktu agar pemanggil emit_status_change selesai tepat setelah update_tx
    for _ in 0..20 {
        if !notifications.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(notifications.lock().unwrap().as_slice(), &[0]);

    // Sekarang uji shutdown_all
    bg_start
        .execute(&json!({ "command": "sleep 30" }))
        .await
        .unwrap();
    assert_eq!(plugin.active_count(), 1);

    plugin.shutdown_all();
    assert_eq!(plugin.active_count(), 0);
}

#[test]
fn requires_confirmation_flags_dangerous_background_commands_only_on_start() {
    let (_plugin, reg) = setup_bg_tool();
    let bg_start = reg.get("background_start").unwrap();
    let bg_output = reg.get("background_output").unwrap();
    let bg_kill = reg.get("background_kill").unwrap();

    assert!(!bg_start.requires_confirmation_for_args(&json!({
        "command": "npm run dev"
    })));
    assert!(bg_start.requires_confirmation_for_args(&json!({
        "command": "rm -rf /tmp/something"
    })));
    assert!(!bg_kill.requires_confirmation_for_args(&json!({
        "id": 1
    })));
    assert!(!bg_output.requires_confirmation_for_args(&json!({
        "id": 1,
        "pattern": "READY"
    })));
}

#[tokio::test]
async fn error_handler_rejects_missing_required_fields_and_invalid_argument_types() {
    let (_plugin, reg) = setup_bg_tool();
    let bg_start = reg.get("background_start").unwrap();
    let bg_output = reg.get("background_output").unwrap();
    let bg_list = reg.get("background_list").unwrap();
    let bg_kill = reg.get("background_kill").unwrap();

    // Missing required fields fail cleanly
    assert!(bg_start.execute(&json!({})).await.is_err());
    assert!(bg_output.execute(&json!({})).await.is_err());
    assert!(bg_kill.execute(&json!({})).await.is_err());
    assert!(bg_list
        .execute(&json!({ "clear_finished": "yes" }))
        .await
        .is_err());

    // Start: mistyped optional fields or timeout_secs == 0 must fail cleanly
    assert!(bg_start
        .execute(&json!({ "command": "echo hi", "timeout_secs": 0 }))
        .await
        .is_err());
    assert!(bg_start
        .execute(&json!({ "command": "echo hi", "timeout_secs": -5 }))
        .await
        .is_err());
    assert!(bg_start
        .execute(&json!({ "command": "echo hi", "timeout_secs": "10" }))
        .await
        .is_err());
    assert!(bg_start
        .execute(&json!({ "command": "echo hi", "cwd": 123 }))
        .await
        .is_err());
    assert!(bg_start
        .execute(&json!({ "command": "echo hi", "label": 456 }))
        .await
        .is_err());

    // Output & wait: mistyped optional parameters must return Err, and huge tail_bytes clamps safely
    let started = bg_start
        .execute(&json!({ "command": "echo ok" }))
        .await
        .unwrap();
    let id = started["id"].as_u64().unwrap();

    assert!(bg_output
        .execute(&json!({ "id": id, "since_byte": -1 }))
        .await
        .is_err());
    assert!(bg_output
        .execute(&json!({ "id": id, "tail_lines": 0 }))
        .await
        .is_err());
    assert!(bg_output
        .execute(&json!({ "id": id, "filter": 999 }))
        .await
        .is_err());
    assert!(bg_output
        .execute(&json!({ "id": id, "wait_timeout_secs": -1 }))
        .await
        .is_err());
    assert!(bg_output
        .execute(&json!({ "id": id, "wait_timeout_secs": 1, "pattern": 42 }))
        .await
        .is_err());

    // 2^32 + 1 must clamp to MAX_OUTPUT_BUFFER_BYTES (not truncate to 1 -> 256 on 32-bit)
    let clamped = bg_output
        .execute(&json!({
            "id": id,
            "tail_bytes": 4_294_967_297u64,
            "wait_timeout_secs": 5
        }))
        .await
        .unwrap();
    assert_eq!(clamped["status"], "completed");
}

#[tokio::test]
async fn completion_notifier_fires_for_autonomous_tasks_and_respects_suppression() {
    let (plugin, reg) = setup_bg_tool();
    let bg_start = reg.get("background_start").unwrap();
    let bg_output = reg.get("background_output").unwrap();
    let bg_kill = reg.get("background_kill").unwrap();

    // Mistyped notify_on_complete rejected cleanly
    assert!(bg_start
        .execute(&json!({ "command": "echo hi", "notify_on_complete": "yes" }))
        .await
        .is_err());

    let events = Arc::new(Mutex::new(Vec::<BgCompletionEvent>::new()));
    let ev_clone = Arc::clone(&events);
    plugin.set_completion_notifier(Arc::new(move |evt| {
        ev_clone.lock().unwrap().push(evt);
    }));

    // 1. Default notify_on_complete: true without active wait -> triggers completion event
    bg_start
        .execute(&json!({
            "label": "auto-task",
            "command": "echo AUTO_RESULT"
        }))
        .await
        .unwrap();

    for _ in 0..40 {
        if !events.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    {
        let evs = events.lock().unwrap();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].label.as_deref(), Some("auto-task"));
        assert_eq!(evs[0].status, "completed");
        assert!(evs[0].output_tail.contains("AUTO_RESULT"));
    }
    events.lock().unwrap().clear();

    // 2. notify_on_complete: false -> suppressed
    let silent = bg_start
        .execute(&json!({
            "command": "echo SILENT",
            "notify_on_complete": false
        }))
        .await
        .unwrap();
    let silent_id = silent["id"].as_u64().unwrap();
    bg_output
        .execute(&json!({ "id": silent_id, "wait_timeout_secs": 5 }))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert!(events.lock().unwrap().is_empty());

    // 3. Active waiter via `background_output(wait_timeout_secs)` -> suppressed (caller already receives result)
    let waited = bg_start
        .execute(&json!({
            "command": "sleep 0.15; echo WAITED_DONE"
        }))
        .await
        .unwrap();
    let waited_id = waited["id"].as_u64().unwrap();
    let wres = bg_output
        .execute(&json!({ "id": waited_id, "wait_timeout_secs": 5 }))
        .await
        .unwrap();
    assert_eq!(wres["status"], "completed");
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert!(events.lock().unwrap().is_empty());

    // 4. Killed task -> suppressed
    let killed = bg_start
        .execute(&json!({ "command": "sleep 30" }))
        .await
        .unwrap();
    let killed_id = killed["id"].as_u64().unwrap();
    bg_kill.execute(&json!({ "id": killed_id })).await.unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(events.lock().unwrap().is_empty());
}

#[test]
fn incremental_since_byte_truncated_by_tail_bytes_emits_skip_banner() {
    let mut buf = RingOutputBuffer::default();
    let payload = vec![b'A'; 20_480]; // 20 KiB (< 64 KiB cap, > 10_000 tail_bytes)
    buf.push_chunk(&payload);

    let slice = buf.query(OutputQuery {
        since_byte: Some(0),
        tail_bytes: 10_000,
        tail_lines: None,
        filter: None,
    });
    assert!(!slice.cursor_reset);
    assert!(slice.truncated);
    assert_eq!(slice.next_byte, 20_480);
    assert!(
        slice.text.contains("10480 byte baru dilewati oleh batas tail_bytes; menampilkan 10000 byte terbaru"),
        "unexpected text: {}",
        &slice.text[..slice.text.len().min(200)]
    );
    assert!(slice.text.ends_with(&"A".repeat(10_000)));
}

#[tokio::test]
async fn bash_features_work_in_background_start() {
    let (_plugin, reg) = setup_bg_tool();
    let bg_start = reg.get("background_start").unwrap();
    let bg_output = reg.get("background_output").unwrap();

    let started = bg_start
        .execute(&json!({
            "command": "set -o pipefail; arr=({1..3}); [[ ${#arr[@]} -eq 3 ]] && time echo \"BG_BASH:${arr[*]}\""
        }))
        .await
        .unwrap();
    let id = started["id"].as_u64().unwrap();

    let waited = bg_output
        .execute(&json!({ "id": id, "wait_timeout_secs": 5 }))
        .await
        .unwrap();
    assert_eq!(waited["status"], "completed");
    assert_eq!(waited["exit_code"], 0);
    let out = waited["output"].as_str().unwrap_or("");
    assert!(out.contains("BG_BASH:1 2 3"), "unexpected output: {}", out);
}

#[tokio::test]
async fn gate_background_plugin_dismiss_notifier_semantics() {
    let (plugin, reg) = setup_bg_tool();
    let dismissed = Arc::new(Mutex::new(Vec::<u32>::new()));
    let dismissed_cb = Arc::clone(&dismissed);
    plugin.set_wakeup_dismiss_notifier(Arc::new(move |ids| {
        dismissed_cb.lock().unwrap().extend_from_slice(ids);
    }));
    let bg_start = reg.get("background_start").unwrap();
    let bg_output = reg.get("background_output").unwrap();
    let bg_list = reg.get("background_list").unwrap();
    let bg_kill = reg.get("background_kill").unwrap();

    // 1. Running task inspected via `background_output` & pattern-matched wait MUST NOT be dismissed yet
    let srv = bg_start
        .execute(&json!({
            "command": "echo SERVER_READY; sleep 30"
        }))
        .await
        .unwrap();
    let srv_id = srv["id"].as_u64().unwrap() as u32;
    let w = bg_output
        .execute(&json!({
            "id": srv_id,
            "pattern": "SERVER_READY",
            "wait_timeout_secs": 5
        }))
        .await
        .unwrap();
    assert_eq!(w["status"], "running");
    assert_eq!(w["matched"], true);
    let _ = bg_output.execute(&json!({ "id": srv_id })).await.unwrap();
    assert!(
        !dismissed.lock().unwrap().contains(&srv_id),
        "running task must not dismiss future completion wakeup"
    );

    // 2. Instant failed task observed via `background_output` MUST dismiss its pending wakeup
    let failed = bg_start
        .execute(&json!({
            "command": "echo EADDRINUSE >&2; exit 1"
        }))
        .await
        .unwrap();
    let failed_id = failed["id"].as_u64().unwrap() as u32;
    for _ in 0..40 {
        let st = bg_output
            .execute(&json!({ "id": failed_id }))
            .await
            .unwrap();
        if st["status"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        dismissed.lock().unwrap().contains(&failed_id),
        "observing finished task via background_output must dismiss wakeup"
    );

    // 3. Finished task observed via `background_list` MUST dismiss its pending wakeup (while running srv_id is untouched)
    dismissed.lock().unwrap().clear();
    let failed2 = bg_start
        .execute(&json!({ "command": "exit 2" }))
        .await
        .unwrap();
    let failed2_id = failed2["id"].as_u64().unwrap() as u32;
    tokio::time::sleep(Duration::from_millis(120)).await;
    let listed = bg_list.execute(&json!({})).await.unwrap();
    assert!(listed["count"].as_u64().unwrap() >= 2);
    {
        let d = dismissed.lock().unwrap();
        assert!(d.contains(&failed2_id), "list must dismiss finished task wakeup");
        assert!(!d.contains(&srv_id), "list must NOT dismiss running task wakeup");
    }

    // 4. `background_list(clear_finished: true)` MUST emit dismiss for removed finished tasks
    dismissed.lock().unwrap().clear();
    let cleared = bg_list
        .execute(&json!({ "clear_finished": true }))
        .await
        .unwrap();
    assert!(cleared["removed"].as_u64().unwrap() >= 2);
    {
        let d = dismissed.lock().unwrap();
        assert!(d.contains(&failed_id));
        assert!(d.contains(&failed2_id));
        assert!(!d.contains(&srv_id));
    }

    // 5. `background_kill` on running task MUST emit dismiss
    dismissed.lock().unwrap().clear();
    let killed = bg_kill.execute(&json!({ "id": srv_id })).await.unwrap();
    assert_eq!(killed["status"], "killed");
    assert!(dismissed.lock().unwrap().contains(&srv_id));
}

#[tokio::test]
async fn background_output_since_byte_with_pattern_ignores_stale_matches_and_validates_pattern_type() {
    let (_plugin, reg) = setup_bg_tool();
    let bg_start = reg.get("background_start").unwrap();
    let bg_output = reg.get("background_output").unwrap();
    let bg_kill = reg.get("background_kill").unwrap();

    let started = bg_start
        .execute(&json!({
            "command": "echo READY_BOOT; sleep 0.25; echo READY_RELOAD; sleep 30"
        }))
        .await
        .unwrap();
    let id = started["id"].as_u64().unwrap();

    // Non-string `pattern` WITHOUT `wait_timeout_secs` must still return a type error (not silently query_output)
    assert!(bg_output
        .execute(&json!({ "id": id, "pattern": 42 }))
        .await
        .is_err());

    // Wait for first READY
    let first = bg_output
        .execute(&json!({
            "id": id,
            "pattern": "READY",
            "wait_timeout_secs": 5
        }))
        .await
        .unwrap();
    assert_eq!(first["matched"], true);
    assert!(first["output"].as_str().unwrap_or("").contains("READY_BOOT"));
    let cursor = first["next_byte"].as_u64().unwrap();

    // Waiting again with `since_byte = cursor` MUST ignore old READY_BOOT and wait for READY_RELOAD
    let second = bg_output
        .execute(&json!({
            "id": id,
            "since_byte": cursor,
            "pattern": "READY",
            "wait_timeout_secs": 5
        }))
        .await
        .unwrap();
    assert_eq!(second["matched"], true);
    assert_eq!(second["wait_timed_out"], false);
    let second_out = second["output"].as_str().unwrap_or("");
    assert!(
        second_out.contains("READY_RELOAD"),
        "expected post-cursor READY_RELOAD, got: {second_out:?}"
    );
    assert!(!second_out.contains("READY_BOOT"));

    bg_kill.execute(&json!({ "id": id })).await.unwrap();
}
