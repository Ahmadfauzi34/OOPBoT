//! TodoPlugin — Manajemen checklist tugas & progress multi-langkah.
//!
//! Kompatibel dengan ekstensi OOPBoT `oopbot-todo`:
//! - Tool `todo` dengan aksi `create`, `update`, `batch`, `list`, `get`, `delete`, `clear`.
//! - Mesin status 4-kondisi (`pending` → `in_progress` → `completed`, plus `deleted` tombstone).
//! - Pelacakan dependensi `blockedBy` (`addBlockedBy` / `removeBlockedBy`) dengan deteksi siklus graf.
//! - Dukungan `owner` dan `metadata` (merge dengan penghapusan key bernilai `null`).
//! - Persistensi per-branch sesi (`customType: "oopbot-todo-state"` & `toolResult.details`)
//!   serta replay otomatis saat resume, switch session, fork, clone, dan compaction.
//! - Render widget Android (`todos`) dan output slash command `/todos`.
//!
//! Struktur modul:
//! - [`state`]: model data (`TaskStatus`, `TaskItem`, `TodoState`, `TodoDetails`), graf dependensi, replay branch.
//! - [`actions`]: validasi argumen & eksekusi aksi `create`/`update`/`batch`/`list`/`get`/`delete`/`clear`.
//! - [`format`]: sanitasi teks (ANSI/bidi), formatter `list`/`get`, widget Android, dan `/todos`.

mod actions;
mod format;
mod state;

#[cfg(test)]
mod tests;

pub use format::{command_text_for_state, sanitize_text, widget_lines_for_state};
pub use state::{
    closes_cycle, replay_branch_entries, TaskItem, TaskStatus, TodoDetails, TodoState,
    NO_TODOS_MESSAGE, TODO_STATE_ENTRY, TODO_WIDGET_KEY,
};

use super::Plugin;
use crate::tools::{Tool, ToolRegistry};
use actions::{execute_create, execute_get, execute_list, execute_update, parse_task_id};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::any::Any;
use std::sync::{Arc, Mutex};

/// Mengembalikan `true` jika nama tool merupakan tool task/todo (termasuk nama legacy `"todo"`).
pub(crate) fn is_task_tool_name(name: &str) -> bool {
    matches!(
        name,
        "todo" | "task_create" | "task_update" | "task_list" | "task_get"
    )
}

pub struct TodoPlugin {
    pub state: Arc<Mutex<TodoState>>,
}

impl Default for TodoPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl TodoPlugin {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(TodoState::new())),
        }
    }

    pub fn with_state(state: Arc<Mutex<TodoState>>) -> Self {
        Self { state }
    }

    pub fn replace_state(&self, new_state: TodoState) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        *guard = new_state;
    }

    pub fn snapshot_state(&self) -> TodoState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn clear_state(&self) -> Option<TodoDetails> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let had_tasks = !guard.tasks.is_empty();
        guard.tasks.clear();
        // Pertahankan next_id tetap naik (monoton) dalam sesi yang sama agar ID lama tidak terpakai ulang.
        let preserved_next_id = guard.next_id.max(1);
        guard.next_id = preserved_next_id;
        if had_tasks {
            Some(TodoDetails {
                action: "clear".to_string(),
                params: json!({ "action": "clear" }),
                tasks: Vec::new(),
                next_id: preserved_next_id,
                error: None,
            })
        } else {
            None
        }
    }

    pub fn get_widget_lines(&self) -> Option<Vec<String>> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        widget_lines_for_state(&state)
    }

    pub fn command_text(&self) -> Option<String> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        command_text_for_state(&state)
    }
}

#[async_trait]
impl Plugin for TodoPlugin {
    fn id(&self) -> &str {
        "oopbot-todo"
    }

    fn aliases(&self) -> Vec<&'static str> {
        vec!["todo", "rpiv-todo"]
    }

    fn name(&self) -> &str {
        "OOPBoT Todo Manager"
    }

    fn description(&self) -> &str {
        "Manajemen checklist task & todo per-sesi dengan dependensi graf, metadata, dan pelacak visual widget Android."
    }

    fn register_tools(&self, registry: &mut ToolRegistry) {
        registry.register(Box::new(TaskCreateTool {
            state: Arc::clone(&self.state),
        }));
        registry.register(Box::new(TaskUpdateTool {
            state: Arc::clone(&self.state),
        }));
        registry.register(Box::new(TaskListTool {
            state: Arc::clone(&self.state),
        }));
        registry.register(Box::new(TaskGetTool {
            state: Arc::clone(&self.state),
        }));
    }

    fn system_prompt_append(&self) -> Option<String> {
        Some(
            "## Todo & Task Management Guidelines\n\
            - Use `task_create`, `task_update`, `task_list`, and `task_get` to track multi-step work (3+ steps) or explicit task lists; skip them for simple questions.\n\
            - Keep at most one task `in_progress` at a time, and mark a task `completed` only after verifying no errors or failing tests remain."
                .to_string(),
        )
    }

    fn render_widget(&self, widget_key: &str) -> Option<Vec<String>> {
        if widget_key == TODO_WIDGET_KEY {
            self.get_widget_lines()
        } else {
            None
        }
    }

    fn on_branch_replay(&self, branch_entries: &[Value]) {
        self.replace_state(replay_branch_entries(branch_entries));
    }

    fn state_entry_for_tool(
        &self,
        tool_name: &str,
        tool_output: &Value,
    ) -> Option<(&'static str, Value)> {
        if is_task_tool_name(tool_name) && tool_output["changed"].as_bool() == Some(true) {
            let details = tool_output.get("details")?;
            if !details.is_null() {
                return Some((TODO_STATE_ENTRY, details.clone()));
            }
        }
        None
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

pub struct TaskCreateTool {
    pub state: Arc<Mutex<TodoState>>,
}

#[async_trait]
impl Tool for TaskCreateTool {
    fn name(&self) -> &'static str {
        "task_create"
    }

    fn description(&self) -> &'static str {
        "Create one task (via `subject`) or multiple tasks atomically (via `tasks`). \
         Supports descriptions, `activeForm`, initial `blockedBy` dependencies, `owner`, and `metadata`."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "subject": {
                    "type": "string",
                    "description": "Concise task title/summary (for creating a single task)."
                },
                "tasks": {
                    "type": "array",
                    "description": "Atomic batch list of tasks to create instead of a single `subject`. Each item supports `subject`, `description`, `activeForm`, `blockedBy`, `dependsOnBatchIndex`, `owner`, and `metadata`.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "subject": { "type": "string" },
                            "description": { "type": "string" },
                            "activeForm": { "type": "string" },
                            "blockedBy": { "type": "array", "items": { "type": "number" } },
                            "dependsOnBatchIndex": { "type": "array", "items": { "type": "number" } },
                            "owner": { "type": "string" },
                            "metadata": { "type": "object" }
                        },
                        "required": ["subject"]
                    }
                },
                "description": {
                    "type": "string",
                    "description": "Detailed task instructions."
                },
                "activeForm": {
                    "type": "string",
                    "description": "Present-continuous status label shown while active (e.g., \"writing unit tests\")."
                },
                "blockedBy": {
                    "type": "array",
                    "items": { "type": "number" },
                    "description": "Initial blocking task IDs."
                },
                "owner": {
                    "type": "string",
                    "description": "Assigned owner/agent."
                },
                "metadata": {
                    "type": "object",
                    "description": "Arbitrary JSON metadata object."
                }
            }
        })
    }

    fn preview(&self, args: &Value) -> String {
        if let Some(arr) = args.get("tasks").and_then(Value::as_array) {
            format!("task_create ({} tasks)", arr.len())
        } else {
            let s = args["subject"].as_str().unwrap_or("");
            format!("task_create: {}", sanitize_text(s))
        }
    }

    async fn execute(&self, args: &Value) -> Result<Value, String> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        execute_create(&mut state, args)
    }
}

pub struct TaskUpdateTool {
    pub state: Arc<Mutex<TodoState>>,
}

#[async_trait]
impl Tool for TaskUpdateTool {
    fn name(&self) -> &'static str {
        "task_update"
    }

    fn description(&self) -> &'static str {
        "Update an existing task's `status` (`pending`, `in_progress`, `completed`, `deleted`), fields, \
         dependencies (`addBlockedBy`/`removeBlockedBy`), `owner`, or `metadata`. \
         Setting `status` to `deleted` tombstones the task and removes it from other tasks' `blockedBy`."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "id": {
                    "type": "number",
                    "description": "Positive task ID >= 1."
                },
                "status": {
                    "type": "string",
                    "enum": ["pending", "in_progress", "completed", "deleted"],
                    "description": "New task status."
                },
                "subject": {
                    "type": "string",
                    "description": "Updated concise task title."
                },
                "description": {
                    "type": "string",
                    "description": "Updated task instructions (pass `null` or empty string to clear)."
                },
                "activeForm": {
                    "type": "string",
                    "description": "Present-continuous status label shown while active (pass `null` or empty string to clear)."
                },
                "addBlockedBy": {
                    "type": "array",
                    "items": { "type": "number" },
                    "description": "Task IDs to add to `blockedBy` (additive merge; cycles rejected)."
                },
                "removeBlockedBy": {
                    "type": "array",
                    "items": { "type": "number" },
                    "description": "Task IDs to remove from `blockedBy`."
                },
                "owner": {
                    "type": "string",
                    "description": "Assigned owner/agent (pass `null` or empty string to clear)."
                },
                "metadata": {
                    "type": "object",
                    "description": "Metadata keys to merge (pass `null` for a key to delete it)."
                }
            },
            "required": ["id"]
        })
    }

    fn preview(&self, args: &Value) -> String {
        match (
            parse_task_id(&args["id"], "id").ok(),
            args["status"].as_str(),
        ) {
            (Some(id), Some(st)) => format!("task_update #{} -> {}", id, st),
            (Some(id), None) => format!("task_update #{}", id),
            _ => "task_update".to_string(),
        }
    }

    async fn execute(&self, args: &Value) -> Result<Value, String> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        execute_update(&mut state, args)
    }
}

pub struct TaskListTool {
    pub state: Arc<Mutex<TodoState>>,
}

#[async_trait]
impl Tool for TaskListTool {
    fn name(&self) -> &'static str {
        "task_list"
    }

    fn description(&self) -> &'static str {
        "List tasks in the current session, optionally filtered by `status`, `owner`, or `includeDeleted`."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "status": {
                    "type": "string",
                    "enum": ["pending", "in_progress", "completed", "deleted"],
                    "description": "Optional status filter."
                },
                "owner": {
                    "type": "string",
                    "description": "Optional owner filter."
                },
                "includeDeleted": {
                    "type": "boolean",
                    "description": "When true, include tombstoned (`deleted`) tasks."
                }
            }
        })
    }

    fn preview(&self, _args: &Value) -> String {
        "task_list".to_string()
    }

    async fn execute(&self, args: &Value) -> Result<Value, String> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        execute_list(&state, args)
    }
}

pub struct TaskGetTool {
    pub state: Arc<Mutex<TodoState>>,
}

#[async_trait]
impl Tool for TaskGetTool {
    fn name(&self) -> &'static str {
        "task_get"
    }

    fn description(&self) -> &'static str {
        "Get full details for a single task by ID, including `blockedBy`, `blocks`, `owner`, and `metadata`."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "id": {
                    "type": "number",
                    "description": "Positive task ID >= 1."
                }
            },
            "required": ["id"]
        })
    }

    fn preview(&self, args: &Value) -> String {
        match parse_task_id(&args["id"], "id").ok() {
            Some(id) => format!("task_get #{}", id),
            None => "task_get".to_string(),
        }
    }

    async fn execute(&self, args: &Value) -> Result<Value, String> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        execute_get(&state, args)
    }
}
