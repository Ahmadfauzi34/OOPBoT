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
        registry.register(Box::new(BackgroundStartTool {
            state: Arc::clone(&self.state),
        }));
        registry.register(Box::new(BackgroundOutputTool {
            state: Arc::clone(&self.state),
        }));
        registry.register(Box::new(BackgroundListTool {
            state: Arc::clone(&self.state),
        }));
        registry.register(Box::new(BackgroundKillTool {
            state: Arc::clone(&self.state),
        }));
    }

    fn system_prompt_append(&self) -> Option<String> {
        Some(
            "## Background Process Guidelines\n\
            - Use `background_start` only for long-running processes (dev servers, long builds, watchers, large downloads); use `run_shell` for short commands.\n\
            - Prefer waiting for completion or a log `pattern` with `background_output` (`wait_timeout_secs`) instead of repeated polling."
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

/// Mengembalikan `true` jika nama tool merupakan tool background process (termasuk nama legacy `"background"`).
pub(crate) fn is_background_tool_name(name: &str) -> bool {
    matches!(
        name,
        "background"
            | "background_start"
            | "background_output"
            | "background_list"
            | "background_kill"
    )
}

pub struct BackgroundStartTool {
    state: Arc<BgState>,
}

#[async_trait]
impl Tool for BackgroundStartTool {
    fn name(&self) -> &'static str {
        "background_start"
    }

    fn description(&self) -> &'static str {
        "Start a long-running shell process (`bash -c`, falling back to `sh -c`) in the background. \
         Use `run_shell` for short commands. Returns the new task `id`."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "Shell command to run in the background."
                },
                "label": {
                    "type": "string",
                    "description": "Optional short label to identify the task in `background_list`."
                },
                "cwd": {
                    "type": "string",
                    "description": "Optional working directory (supports `~`)."
                },
                "env": {
                    "type": "object",
                    "description": "Additional environment variables (string key-value map)."
                },
                "timeout_secs": {
                    "type": "integer",
                    "description": "Optional execution timeout in seconds (max 86400); the process is terminated if exceeded."
                },
                "notify_on_complete": {
                    "type": "boolean",
                    "description": "Optional (default true): automatically wake the agent with a follow-up when the process finishes, fails, or times out."
                }
            },
            "required": ["command"]
        })
    }

    fn requires_confirmation(&self) -> bool {
        false
    }

    fn requires_confirmation_for_args(&self, args: &Value) -> bool {
        args["command"]
            .as_str()
            .map(is_dangerous_shell_command)
            .unwrap_or(false)
    }

    fn preview(&self, args: &Value) -> String {
        let cmd = truncate(args["command"].as_str().unwrap_or(""), 60);
        if let Some(label) = args["label"].as_str().filter(|s| !s.trim().is_empty()) {
            format!("background_start [{}]: {}", label.trim(), cmd)
        } else {
            format!("background_start: {}", cmd)
        }
    }

    async fn execute(&self, args: &Value) -> Result<Value, String> {
        process::start_task(&self.state, args).await
    }
}

pub struct BackgroundOutputTool {
    state: Arc<BgState>,
}

#[async_trait]
impl Tool for BackgroundOutputTool {
    fn name(&self) -> &'static str {
        "background_output"
    }

    fn description(&self) -> &'static str {
        "Read status and logs for a background task by ID. Pass `wait_timeout_secs` and/or `pattern` \
         to wait (event-driven) for completion or matching output before returning; otherwise reads immediately. \
         Supports incremental `since_byte` cursor, `tail_lines`, `tail_bytes`, and `filter`."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "id": {
                    "type": "integer",
                    "description": "Background task ID."
                },
                "wait_timeout_secs": {
                    "type": "integer",
                    "description": "Optional event wait timeout in seconds (1-60). When set (or when `pattern` is set), waits until the process exits or `pattern` appears."
                },
                "pattern": {
                    "type": "string",
                    "description": "Optional log substring to wait for (e.g., \"Listening on\" or \"READY\")."
                },
                "since_byte": {
                    "type": "integer",
                    "description": "Byte offset cursor (previous `next_byte`) for incremental log reading."
                },
                "tail_bytes": {
                    "type": "integer",
                    "description": "Maximum trailing output bytes returned (default 10000, max 65536)."
                },
                "tail_lines": {
                    "type": "integer",
                    "description": "Return only the last N lines (max 2000)."
                },
                "filter": {
                    "type": "string",
                    "description": "Filter output to lines containing this case-insensitive substring."
                }
            },
            "required": ["id"]
        })
    }

    fn preview(&self, args: &Value) -> String {
        let id = args["id"].as_u64().unwrap_or(0);
        if let Some(pat) = args["pattern"].as_str().filter(|s| !s.trim().is_empty()) {
            format!("background_output #{} wait pattern='{}'", id, truncate(pat, 30))
        } else if let Some(wait) = args["wait_timeout_secs"].as_u64() {
            format!("background_output #{} wait={}s", id, wait)
        } else {
            format!(
                "background_output #{} (since={})",
                id,
                args["since_byte"]
                    .as_u64()
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "tail".to_string())
            )
        }
    }

    async fn execute(&self, args: &Value) -> Result<Value, String> {
        let pattern = process::optional_str_arg(args, "pattern")?
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let should_wait = args.get("wait_timeout_secs").is_some_and(|v| !v.is_null())
            || args.get("timeout_secs").is_some_and(|v| !v.is_null())
            || pattern.is_some();
        if should_wait {
            process::wait_for_task(&self.state, args).await
        } else {
            process::query_output(&self.state, args)
        }
    }
}

pub struct BackgroundListTool {
    state: Arc<BgState>,
}

#[async_trait]
impl Tool for BackgroundListTool {
    fn name(&self) -> &'static str {
        "background_list"
    }

    fn description(&self) -> &'static str {
        "List active and finished background tasks. Set `clear_finished: true` to clear finished task history."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "clear_finished": {
                    "type": "boolean",
                    "description": "When true, remove finished tasks from history while keeping running tasks."
                }
            }
        })
    }

    fn preview(&self, args: &Value) -> String {
        if args["clear_finished"].as_bool() == Some(true) {
            "background_list (clear_finished)".to_string()
        } else {
            "background_list".to_string()
        }
    }

    async fn execute(&self, args: &Value) -> Result<Value, String> {
        if process::optional_bool_arg(args, "clear_finished")?.unwrap_or(false) {
            Ok(process::clear_finished(&self.state))
        } else {
            Ok(process::list_tasks(&self.state))
        }
    }
}

pub struct BackgroundKillTool {
    state: Arc<BgState>,
}

#[async_trait]
impl Tool for BackgroundKillTool {
    fn name(&self) -> &'static str {
        "background_kill"
    }

    fn description(&self) -> &'static str {
        "Terminate a running background task and its child process group by ID."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "id": {
                    "type": "integer",
                    "description": "Background task ID to terminate."
                }
            },
            "required": ["id"]
        })
    }

    fn preview(&self, args: &Value) -> String {
        format!("background_kill #{}", args["id"].as_u64().unwrap_or(0))
    }

    async fn execute(&self, args: &Value) -> Result<Value, String> {
        process::kill_task(&self.state, args)
    }
}
