//! BackgroundPlugin — Manajemen proses latar belakang OOPBoT.
//!
//! Fitur & organisasi modul:
//! - [`buffer`]: *tail* ring buffer terbatas per task (64 KiB cap) untuk mencegah OOM pada
//!   proses berumur panjang, mendukung cursor inkremental (`since_byte` → `next_byte`),
//!   `tail_lines`, filter baris case-insensitive, dan pencocokan pola UTF-8 aman.
//! - [`process`]: manajemen siklus hidup proses (`start`, `list`, `output`, `wait`, `kill`,
//!   `clear`), isolasi process group Unix (`process_group(0)`), dukungan `cwd`/`env`/`label`,
//!   wait berbasis event (`tokio::sync::watch`), timeout otomatis, notifikasi perubahan status,
//!   dan pembersihan seluruh proses anak saat `Drop`/`shutdown_all`.

pub mod buffer;
pub mod process;

#[cfg(test)]
mod tests;

pub use buffer::{
    DEFAULT_OUTPUT_RETURN_BYTES, MAX_LIST_PREVIEW_BYTES, MAX_OUTPUT_BUFFER_BYTES,
};
pub use process::{
    BgCompletionEvent, CompletionNotifier, StatusNotifier, WakeupDismissNotifier,
    DEFAULT_WAIT_TIMEOUT_SECS, MAX_RETAINED_TASKS, MAX_RUNNING_TASKS, MAX_TIMEOUT_SECS,
    MAX_WAIT_TIMEOUT_SECS,
};

use super::Plugin;
use crate::tools::{is_dangerous_shell_command, truncate, Tool, ToolRegistry};
use async_trait::async_trait;
use process::BgState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::any::Any;
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BgTaskInfo {
    pub id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    pub status: String,
    pub output: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub total_output_bytes: u64,
    pub truncated: bool,
    pub elapsed_secs: u64,
}

pub struct BackgroundPlugin {
    state: Arc<BgState>,
}

impl Default for BackgroundPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl BackgroundPlugin {
    pub fn new() -> Self {
        Self {
            state: Arc::new(BgState::new()),
        }
    }

    /// Jumlah proses background yang sedang berjalan (`status == "running"`).
    pub fn active_count(&self) -> usize {
        self.state.active_count()
    }

    /// Daftarkan callback untuk menerima jumlah proses aktif saat task background
    /// selesai atau timeout secara mandiri.
    pub fn set_status_notifier(&self, notifier: StatusNotifier) {
        self.state.set_status_notifier(notifier);
    }

    /// Daftarkan callback auto-wakeup untuk membangunkan agen ketika task background
    /// selesai/gagal/timeout secara mandiri di latar belakang.
    pub fn set_completion_notifier(&self, notifier: CompletionNotifier) {
        self.state.set_completion_notifier(notifier);
    }

    /// Daftarkan callback untuk membatalkan pending auto-wakeup ketika agen sudah mengobservasi
    /// hasil akhir task (`output`/`wait`/`list`) atau menghentikan/membersihkannya (`kill`/`clear`/`shutdown_all`).
    pub fn set_wakeup_dismiss_notifier(&self, notifier: WakeupDismissNotifier) {
        self.state.set_wakeup_dismiss_notifier(notifier);
    }

    /// Hentikan seluruh proses background yang sedang aktif (termasuk process group anaknya).
    pub fn shutdown_all(&self) {
        self.state.shutdown_all();
    }
}

#[async_trait]
impl Plugin for BackgroundPlugin {
    fn id(&self) -> &str {
        "oopbot-background"
    }

    fn aliases(&self) -> Vec<&'static str> {
        vec!["background", "bg"]
    }

    fn name(&self) -> &str {
        "OOPBoT Background"
    }

    fn description(&self) -> &str {
        "Menjalankan proses shell di latar belakang, memantau log (inkremental & filter), menunggu event/pattern (`wait`), dan menghentikan proses"
    }

    fn register_tools(&self, registry: &mut ToolRegistry) {
        registry.register(Box::new(BackgroundTool {
            state: Arc::clone(&self.state),
        }));
    }

    fn system_prompt_append(&self) -> Option<String> {
        Some(
            "## Background Process Guidelines\n\
            - Use `background` ONLY for long-running processes (dev servers, long builds, watchers, large downloads). For short/one-off shell commands, use `run_shell`.\n\
            - Action `start`: requires `command`; optional `label`, `cwd`, `env`, `timeout_secs`, and `notify_on_complete` (default `true` to auto-wake the agent on completion; set `false` for fire-and-forget tasks).\n\
            - Action `wait`: efficiently wait (event-driven) for completion or a log `pattern` match using `wait_timeout_secs` (default 15s, max 60s) instead of repeated polling.\n\
            - Action `output`: read incremental logs with `since_byte` -> `next_byte`, or filter via `tail_lines`, `tail_bytes`, and `filter`.\n\
            - Actions `list`, `kill`, and `clear`: inspect active/completed tasks, terminate a process and its children, or clear finished task history."
                .to_string(),
        )
    }

    fn channel_status(&self) -> Option<(&'static str, Value)> {
        Some(("background", json!({ "active": self.active_count() })))
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

pub struct BackgroundTool {
    state: Arc<BgState>,
}

#[async_trait]
impl Tool for BackgroundTool {
    fn name(&self) -> &'static str {
        "background"
    }

    fn description(&self) -> &'static str {
        "Start and manage long-running background shell processes (`bash -c` on Termux/Linux, falling back to `sh -c`) via `start`, `list`, `output`, `wait`, `kill`, and `clear`."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["start", "list", "output", "wait", "kill", "clear"],
                    "description": "Background process management action."
                },
                "command": {
                    "type": "string",
                    "description": "Shell command to execute (required for `start`)."
                },
                "label": {
                    "type": "string",
                    "description": "Optional short label to identify the task in `list`."
                },
                "cwd": {
                    "type": "string",
                    "description": "Optional working directory for `start` (supports `~`)."
                },
                "env": {
                    "type": "object",
                    "description": "Additional environment variables (string key-value map) for `start`."
                },
                "id": {
                    "type": "integer",
                    "description": "Background task ID (required for `output`, `wait`, and `kill`)."
                },
                "timeout_secs": {
                    "type": "integer",
                    "description": "Optional execution timeout in seconds (max 86400) for `start`; the process is terminated if exceeded."
                },
                "notify_on_complete": {
                    "type": "boolean",
                    "description": "Optional (default true): automatically wake the agent with a follow-up when the process finishes, fails, or times out."
                },
                "wait_timeout_secs": {
                    "type": "integer",
                    "description": "Event wait timeout for `wait` in seconds (default 15, max 60)."
                },
                "pattern": {
                    "type": "string",
                    "description": "Optional log substring/pattern for `wait` to match (e.g., \"Listening on\" or \"READY\")."
                },
                "since_byte": {
                    "type": "integer",
                    "description": "Byte offset cursor (previous `next_byte`) for incremental log reading in `output`."
                },
                "tail_bytes": {
                    "type": "integer",
                    "description": "Maximum trailing output bytes returned for `output`/`wait` (default 10000, max 65536)."
                },
                "tail_lines": {
                    "type": "integer",
                    "description": "Return only the last N lines for `output` (max 2000)."
                },
                "filter": {
                    "type": "string",
                    "description": "Filter `output` to lines containing this case-insensitive substring."
                }
            },
            "required": ["action"]
        })
    }

    fn requires_confirmation(&self) -> bool {
        false
    }

    fn requires_confirmation_for_args(&self, args: &Value) -> bool {
        let action = args["action"].as_str().unwrap_or("");
        if action == "start" {
            return args["command"]
                .as_str()
                .map(is_dangerous_shell_command)
                .unwrap_or(false);
        }
        false
    }

    fn preview(&self, args: &Value) -> String {
        let action = args["action"].as_str().unwrap_or("list");
        match action {
            "start" => {
                let cmd = truncate(args["command"].as_str().unwrap_or(""), 60);
                if let Some(label) = args["label"].as_str().filter(|s| !s.trim().is_empty()) {
                    format!("background start [{}]: {}", label.trim(), cmd)
                } else {
                    format!("background start: {}", cmd)
                }
            }
            "output" => format!(
                "background output #{} (since={})",
                args["id"].as_u64().unwrap_or(0),
                args["since_byte"]
                    .as_u64()
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "tail".to_string())
            ),
            "wait" => {
                let id = args["id"].as_u64().unwrap_or(0);
                if let Some(pat) = args["pattern"].as_str().filter(|s| !s.trim().is_empty()) {
                    format!("background wait #{} pattern='{}'", id, truncate(pat, 30))
                } else {
                    format!("background wait #{}", id)
                }
            }
            "kill" => format!("background kill #{}", args["id"].as_u64().unwrap_or(0)),
            "clear" => "background clear".to_string(),
            _ => format!("background {}", action),
        }
    }

    async fn execute(&self, args: &Value) -> Result<Value, String> {
        let action = args["action"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                "argumen 'action' (string) wajib diisi (start, list, output, wait, kill, atau clear)"
                    .to_string()
            })?;
        match action {
            "start" => process::start_task(&self.state, args).await,
            "list" => Ok(process::list_tasks(&self.state)),
            "output" => process::query_output(&self.state, args),
            "wait" => process::wait_for_task(&self.state, args).await,
            "kill" => process::kill_task(&self.state, args),
            "clear" => Ok(process::clear_finished(&self.state)),
            other => Err(format!(
                "Aksi background tidak dikenal: '{}' (gunakan start, list, output, wait, kill, atau clear)",
                other
            )),
        }
    }
}
