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
use actions::{
    execute_batch, execute_clear, execute_create, execute_delete, execute_get, execute_list,
    execute_update, parse_task_id,
};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::any::Any;
use std::sync::{Arc, Mutex};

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
        registry.register(Box::new(TodoTool {
            state: Arc::clone(&self.state),
        }));
    }

    fn system_prompt_append(&self) -> Option<String> {
        Some(
            "## Todo & Task Management Guidelines\n\
            - Use `todo` for multi-step work (3+ steps), when the user gives a list of tasks, or to track an action plan. Skip it for simple conversational questions.\n\
            - Actions: `create` (single via `subject` or batch via `tasks`), `update`, `batch` (atomic `create`/`update`/`delete` `operations`), `list`, `get`, `delete`, `clear`.\n\
            - 4-state lifecycle: `pending` -> `in_progress` -> `completed`, plus `deleted` (tombstone). A `completed` task can only transition to `deleted`.\n\
            - Tasks with unfinished `blockedBy` dependencies (`pending`/`in_progress`) cannot move to `in_progress` or `completed` until blockers complete or are deleted.\n\
            - Mark a task `in_progress` with `activeForm` (e.g., \"writing unit tests\") when starting it, and mark it `completed` only after verifying no errors or failing tests remain. Prefer one `in_progress` task at a time.\n\
            - Use `blockedBy` (or `dependsOnBatchIndex` in batch `create.tasks`) for initial dependencies, and `addBlockedBy` / `removeBlockedBy` on `update` (cycles are rejected).\n\
            - Supports `owner` and `metadata` (pass `null` for a `metadata` key on `update` to remove it; pass `null` or `\"\"` for `description`/`activeForm`/`owner` to clear it).\n\
            - Changes persist automatically in the session branch and update the user's Android UI widget."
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
        if tool_name == "todo" && tool_output["changed"].as_bool() == Some(true) {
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

pub struct TodoTool {
    pub state: Arc<Mutex<TodoState>>,
}

#[async_trait]
impl Tool for TodoTool {
    fn name(&self) -> &'static str {
        "todo"
    }

    fn description(&self) -> &'static str {
        "Manage a structured task list to track multi-step progress. \
        Actions: `create` (one task via `subject` or many via `tasks`), `update` (status/fields/dependencies/owner/metadata), \
        `batch` (atomic list of create/update/delete operations), `list` (optional status/owner/includeDeleted filters), \
        `get` (full details for one task including `blocks`), `delete` (tombstone and unlink `blockedBy`), `clear` (remove all tasks without resetting `nextId`). \
        States: `pending` -> `in_progress` -> `completed`, plus `deleted`."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["create", "update", "batch", "list", "get", "delete", "clear"],
                    "description": "Todo operation to perform."
                },
                "id": {
                    "type": "number",
                    "description": "Positive task ID >= 1 (required for `update`, `get`, and `delete`)."
                },
                "subject": {
                    "type": "string",
                    "description": "Concise task title/summary (required for single `create`)."
                },
                "tasks": {
                    "type": "array",
                    "description": "Task list for atomic batch `create` (replaces single `subject`); each item supports `subject`, `description`, `activeForm`, `blockedBy`, `dependsOnBatchIndex`, `owner`, and `metadata`.",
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
                "operations": {
                    "type": "array",
                    "description": "Atomic list of operations for `batch` (each item must have `action`: `create`|`update`|`delete` and its arguments).",
                    "items": { "type": "object" }
                },
                "description": {
                    "type": "string",
                    "description": "Detailed task instructions (pass `null` or empty string on `update` to clear)."
                },
                "activeForm": {
                    "type": "string",
                    "description": "Present-continuous status label shown while active (e.g., \"writing unit tests\")."
                },
                "status": {
                    "type": "string",
                    "enum": ["pending", "in_progress", "completed", "deleted"],
                    "description": "New task status (for `update`) or status filter (for `list`)."
                },
                "blockedBy": {
                    "type": "array",
                    "items": { "type": "number" },
                    "description": "Initial blocking task IDs (for `create`)."
                },
                "addBlockedBy": {
                    "type": "array",
                    "items": { "type": "number" },
                    "description": "Task IDs to add to `blockedBy` (for `update`, additive merge)."
                },
                "removeBlockedBy": {
                    "type": "array",
                    "items": { "type": "number" },
                    "description": "Task IDs to remove from `blockedBy` (for `update`)."
                },
                "owner": {
                    "type": "string",
                    "description": "Assigned owner/agent (for `create`/`update`, or filter for `list`)."
                },
                "metadata": {
                    "type": "object",
                    "description": "Arbitrary JSON metadata object (pass `null` for a key on `update` to delete that key)."
                },
                "includeDeleted": {
                    "type": "boolean",
                    "description": "When true on `list`, include tombstoned (`deleted`) tasks."
                }
            },
            "required": ["action"]
        })
    }

    fn preview(&self, args: &Value) -> String {
        let action = args["action"].as_str().unwrap_or("unknown");
        let id = parse_task_id(&args["id"], "id").ok();
        let subject = args["subject"].as_str().unwrap_or("");
        match (action, id, subject) {
            ("create", _, _) if args.get("tasks").and_then(Value::as_array).is_some() => {
                let n = args["tasks"].as_array().map(|a| a.len()).unwrap_or(0);
                format!("todo create batch ({} tasks)", n)
            }
            ("create", _, s) => format!("todo create: {}", sanitize_text(s)),
            ("batch", _, _) => {
                let n = args["operations"].as_array().map(|a| a.len()).unwrap_or(0);
                format!("todo batch ({} ops)", n)
            }
            ("update", Some(i), _) => format!("todo update #{}", i),
            ("get", Some(i), _) => format!("todo get #{}", i),
            ("delete", Some(i), _) => format!("todo delete #{}", i),
            ("list", _, _) => "todo list".to_string(),
            _ => format!("todo {}", action),
        }
    }

    async fn execute(&self, args: &Value) -> Result<Value, String> {
        let action = args["action"]
            .as_str()
            .ok_or_else(|| "argumen 'action' wajib diisi".to_string())?;

        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());

        match action {
            "create" => execute_create(&mut state, args),
            "update" => execute_update(&mut state, args),
            "batch" => execute_batch(&mut state, args),
            "list" => execute_list(&state, args),
            "get" => execute_get(&state, args),
            "delete" => execute_delete(&mut state, args),
            "clear" => execute_clear(&mut state, args),
            other => Err(format!("Aksi '{}' tidak dikenal untuk tool todo", other)),
        }
    }
}
