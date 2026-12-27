use super::{RpcServer, RpcUiState};
use crate::agent::{AgentEvent, EventSink, StepsOutcome, ToolStatus};
use crate::plugins::PluginRegistry;
use crate::common::time::epoch_ms;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Konversi nama & argumen tool internal `oopbot` ke format tampilan `ChatTimeline.kt` & `StepFigure.kt`.
pub(super) fn map_tool_for_oopbot_ui(tool_name: &str, args: &Value) -> (String, Value) {
    match tool_name {
        "run_shell" => ("bash".to_string(), args.clone()),
        "read_file" => ("read".to_string(), args.clone()),
        "write_file" => ("write".to_string(), args.clone()),
        "edit_file" => ("edit".to_string(), args.clone()),
        "list_dir" => ("ls".to_string(), args.clone()),
        "todo" => ("todo".to_string(), args.clone()),
        "web_search" => ("web_search".to_string(), args.clone()),
        "fetch_page" => ("fetch_page".to_string(), args.clone()),
        "background" => ("background".to_string(), args.clone()),
        other => (other.to_string(), args.clone()),
    }
}

/// Teks timeline untuk ToolCallEnd. Hasil terpotong berbentuk wrapper
/// `{truncated, text}` tanpa field `error` — cabang Error/Rejected wajib
/// menampilkan teks wrapper itu (termasuk baris guard), bukan literal
/// "error" dari field yang sudah hilang.
pub(super) fn tool_end_display(
    status: &ToolStatus,
    tool_name: &str,
    output: &Value,
) -> (String, bool) {
    if output["truncated"].as_bool() == Some(true) {
        if let Some(text) = output["text"].as_str() {
            return (text.to_string(), !matches!(status, ToolStatus::Done));
        }
    }
    match status {
        ToolStatus::Rejected => (
            output["error"]
                .as_str()
                .unwrap_or("User menolak eksekusi tool ini. Tanyakan alternatif ke user.")
                .to_string(),
            true,
        ),
        ToolStatus::Error => (
            output["error"].as_str().unwrap_or("error").to_string(),
            true,
        ),
        _ => format_tool_output(tool_name, output),
    }
}

pub(super) fn format_tool_output(tool_name: &str, val: &Value) -> (String, bool) {
    // Hasil terpotong kehilangan field aslinya (stdout/content/...);
    // teks wrapper — termasuk baris guard — adalah permukaan timeline-nya.
    if val["truncated"].as_bool() == Some(true) {
        if let Some(text) = val["text"].as_str() {
            return (text.to_string(), false);
        }
    }
    match tool_name {
        "run_shell" => {
            let stdout = val["stdout"].as_str().unwrap_or_default();
            let stderr = val["stderr"].as_str().unwrap_or_default();
            let code = val["exit_code"].as_i64().unwrap_or(0);
            let mut out = String::new();
            if !stdout.is_empty() {
                out.push_str(stdout);
            }
            if !stderr.is_empty() {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(stderr);
            }
            if code != 0 {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                // StepFigure.kt membaca baris terakhir `Command exited with code <N>`
                out.push_str(&format!("Command exited with code {}", code));
            }
            (out, code != 0)
        }
        "read_file" => {
            let content = val["content"].as_str().unwrap_or_default().to_string();
            (content, false)
        }
        "write_file" => {
            let bytes = val["bytes_written"].as_u64().unwrap_or(0);
            (format!("Wrote {} bytes", bytes), false)
        }
        "edit_file" => {
            let path = val["path"].as_str().unwrap_or("");
            let edits = val["edits_applied"].as_u64().unwrap_or(0);
            let added = val["lines_added"].as_u64().unwrap_or(0);
            let removed = val["lines_removed"].as_u64().unwrap_or(0);
            if path.is_empty() {
                (
                    format!("Edited ({} edit, +{} / -{})", edits, added, removed),
                    false,
                )
            } else {
                (
                    format!(
                        "Edited {} ({} edit, +{} / -{})",
                        path, edits, added, removed
                    ),
                    false,
                )
            }
        }
        "list_dir" => {
            if let Some(entries) = val["entries"].as_array() {
                let lines: Vec<String> = entries
                    .iter()
                    .map(|e| {
                        let name = e["name"].as_str().unwrap_or_default();
                        let kind = e["type"].as_str().unwrap_or("file");
                        if kind == "dir" {
                            format!("{}/", name)
                        } else {
                            name.to_string()
                        }
                    })
                    .collect();
                (lines.join("\n"), false)
            } else {
                (val.to_string(), false)
            }
        }
        "todo" | "task_create" | "task_update" | "task_list" | "task_get" => {
            if let Some(msg) = val["message"].as_str() {
                (msg.to_string(), val["status"].as_str() == Some("error"))
            } else {
                (serde_json::to_string_pretty(val).unwrap_or_default(), false)
            }
        }
        "web_search" => {
            let count = val["count"].as_u64().unwrap_or(0);
            let engine = val["engine"].as_str().unwrap_or("");
            let mut out = if engine.is_empty() {
                format!("Ditemukan {} hasil pencarian:\n", count)
            } else {
                format!("Ditemukan {} hasil pencarian ({}):\n", count, engine)
            };
            if let Some(note) = val["note"].as_str().filter(|s| !s.is_empty()) {
                out.push_str(&format!("Catatan: {}\n", note));
            }
            if let Some(summary) = val["summary"].as_str().filter(|s| !s.is_empty()) {
                out.push_str(&format!("Ringkasan: {}\n", summary));
            }
            if let Some(results) = val["results"].as_array() {
                for (idx, r) in results.iter().enumerate() {
                    let title = r["title"].as_str().unwrap_or("");
                    let url = r["url"].as_str().unwrap_or("");
                    let snippet = r["snippet"].as_str().unwrap_or("");
                    let source = r["source"].as_str().unwrap_or("");
                    if source.is_empty() {
                        out.push_str(&format!("{}. [{}]({})\n   {}\n", idx + 1, title, url, snippet));
                    } else {
                        out.push_str(&format!(
                            "{}. [{}]({}) [{}]\n   {}\n",
                            idx + 1,
                            title,
                            url,
                            source,
                            snippet
                        ));
                    }
                }
            }
            (out, false)
        }
        "fetch_page" => {
            let content = val["content"].as_str().unwrap_or_default();
            (content.to_string(), false)
        }
        "background"
        | "background_start"
        | "background_output"
        | "background_list"
        | "background_kill" => {
            if let Some(msg) = val["message"].as_str() {
                (msg.to_string(), false)
            } else if let Some(out) = val["output"].as_str() {
                (out.to_string(), false)
            } else {
                (serde_json::to_string_pretty(val).unwrap_or_default(), false)
            }
        }
        "notify_user" => {
            let lvl = val["level"].as_str().unwrap_or("info");
            let msg = val["message"].as_str().unwrap_or_default();
            (format!("[{}] {}", lvl, msg), false)
        }
        "ask_user" => {
            let status = val["status"].as_str().unwrap_or("answered");
            let kind = val["kind"].as_str().unwrap_or("input");
            let out = match status {
                "answered" => {
                    if let Some(confirmed) = val["confirmed"].as_bool() {
                        format!(
                            "User menjawab ({}): {}",
                            kind,
                            if confirmed { "Ya" } else { "Tidak" }
                        )
                    } else {
                        let ans = val["value"].as_str().unwrap_or_default();
                        format!("User menjawab ({}): {}", kind, ans)
                    }
                }
                "cancelled" => format!("User membatalkan dialog ({})", kind),
                "timeout" => format!("Dialog ({}) melewati batas waktu tanpa jawaban", kind),
                _ => serde_json::to_string_pretty(val).unwrap_or_default(),
            };
            (out, false)
        }
        _ => (val.to_string(), false),
    }
}


/// Status internal pelacakan langkah pesan asisten untuk satu giliran obrolan.
#[derive(Debug, Default)]
struct RpcEventSinkInternal {
    step_start_ms: u64,
    current_content_idx: usize,
    content_blocks: Vec<Value>,
    assistant_msg_started: bool,
    pending_tool_calls: HashMap<String, (String, Value)>,
}

type EventEmitter = Box<dyn Fn(&Value) + Send + Sync>;

/// Sink event yang menerjemahkan deretan [`AgentEvent`] dari loop agen menjadi
/// baris-baris JSONL protokol OOPBoT (`agent_start`, `message_start`, `message_update`,
/// `tool_execution_start/end`, `toolResult`, `turn_end`, dll.).
pub struct RpcEventSink {
    ui_state: Arc<Mutex<RpcUiState>>,
    internal: Mutex<RpcEventSinkInternal>,
    emitter: Option<EventEmitter>,
    defer_settled: Arc<AtomicBool>,
    plugins: Option<Arc<PluginRegistry>>,
}

impl RpcEventSink {
    pub fn new(ui_state: Arc<Mutex<RpcUiState>>) -> Self {
        Self {
            ui_state,
            internal: Mutex::new(RpcEventSinkInternal::default()),
            emitter: None,
            defer_settled: Arc::new(AtomicBool::new(false)),
            plugins: None,
        }
    }

    pub fn with_emitter(
        ui_state: Arc<Mutex<RpcUiState>>,
        emitter: impl Fn(&Value) + Send + Sync + 'static,
    ) -> Self {
        Self {
            ui_state,
            internal: Mutex::new(RpcEventSinkInternal::default()),
            emitter: Some(Box::new(emitter)),
            defer_settled: Arc::new(AtomicBool::new(false)),
            plugins: None,
        }
    }

    pub fn with_defer_settled(mut self, defer_settled: Arc<AtomicBool>) -> Self {
        self.defer_settled = defer_settled;
        self
    }

    pub fn with_plugins(mut self, plugins: Arc<PluginRegistry>) -> Self {
        self.plugins = Some(plugins);
        self
    }

    fn emit(&self, val: &Value) {
        if let Some(emitter) = &self.emitter {
            emitter(val);
        } else {
            RpcServer::send_line(val);
        }
    }
}

impl EventSink for RpcEventSink {
    fn on_event(&self, event: &AgentEvent) {
        match event {
            AgentEvent::TurnStart {
                session_id: _,
                model: _,
            } => {
                let mut internal = self.internal.lock().unwrap_or_else(|e| e.into_inner());
                internal.step_start_ms = epoch_ms();
                internal.current_content_idx = 0;
                internal.content_blocks.clear();
                internal.assistant_msg_started = false;
                internal.pending_tool_calls.clear();

                self.emit(&json!({ "type": "agent_start" }));
            }
            AgentEvent::Thinking {
                step_index: _,
                text,
                thought_signature,
            } => {
                if text.trim().is_empty() {
                    return;
                }
                let mut internal = self.internal.lock().unwrap_or_else(|e| e.into_inner());
                if !internal.assistant_msg_started {
                    self.emit(&json!({
                        "type": "message_start",
                        "message": {
                            "role": "assistant",
                            "content": [],
                            "timestamp": internal.step_start_ms
                        }
                    }));
                    internal.assistant_msg_started = true;
                }
                let idx = internal.current_content_idx;
                self.emit(&json!({
                    "type": "message_update",
                    "assistantMessageEvent": {
                        "type": "thinking_start",
                        "contentIndex": idx
                    }
                }));
                self.emit(&json!({
                    "type": "message_update",
                    "assistantMessageEvent": {
                        "type": "thinking_end",
                        "contentIndex": idx,
                        "content": text
                    }
                }));
                let mut thinking_block = json!({
                    "type": "thinking",
                    "thinking": text
                });
                if let Some(sig) = thought_signature
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    thinking_block["thoughtSignature"] = json!(sig);
                }
                internal.content_blocks.push(thinking_block);
                internal.current_content_idx += 1;
            }
            AgentEvent::ToolCallStart {
                step_index: _,
                call_id,
                tool_name,
                args,
                preview: _,
                requires_confirmation: _,
                thought_signature,
            } => {
                let (ui_tool_name, ui_args) = map_tool_for_oopbot_ui(tool_name, args);
                let mut internal = self.internal.lock().unwrap_or_else(|e| e.into_inner());
                if !internal.assistant_msg_started {
                    self.emit(&json!({
                        "type": "message_start",
                        "message": {
                            "role": "assistant",
                            "content": [],
                            "timestamp": internal.step_start_ms
                        }
                    }));
                    internal.assistant_msg_started = true;
                }
                let idx = internal.current_content_idx;
                self.emit(&json!({
                    "type": "message_update",
                    "assistantMessageEvent": {
                        "type": "toolcall_start",
                        "contentIndex": idx,
                        "id": call_id,
                        "toolName": ui_tool_name
                    }
                }));
                self.emit(&json!({
                    "type": "message_update",
                    "assistantMessageEvent": {
                        "type": "toolcall_end",
                        "contentIndex": idx,
                        "toolCall": {
                            "id": call_id,
                            "name": ui_tool_name,
                            "arguments": ui_args
                        }
                    }
                }));
                let mut tool_block = json!({
                    "type": "toolCall",
                    "id": call_id,
                    "name": ui_tool_name,
                    "arguments": ui_args
                });
                if let Some(sig) = thought_signature
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    tool_block["thoughtSignature"] = json!(sig);
                }
                internal.content_blocks.push(tool_block);
                internal.current_content_idx += 1;
                internal
                    .pending_tool_calls
                    .insert(call_id.clone(), (ui_tool_name.clone(), ui_args.clone()));

                self.emit(&json!({
                    "type": "tool_execution_start",
                    "toolCallId": call_id,
                    "toolName": ui_tool_name,
                    "args": ui_args
                }));
            }
            AgentEvent::ToolCallEnd {
                step_index: _,
                call_id,
                tool_name,
                status,
                output,
                duration_ms: _,
            } => {
                let mut internal = self.internal.lock().unwrap_or_else(|e| e.into_inner());
                if internal.assistant_msg_started {
                    let assistant_msg = json!({
                        "role": "assistant",
                        "content": internal.content_blocks.clone(),
                        "stopReason": "toolUse",
                        "timestamp": internal.step_start_ms,
                        "durationMs": epoch_ms().saturating_sub(internal.step_start_ms),
                    });
                    self.emit(&json!({
                        "type": "message_end",
                        "message": assistant_msg
                    }));
                    {
                        let mut state = self.ui_state.lock().unwrap_or_else(|e| e.into_inner());
                        state.ui_messages.push(assistant_msg.clone());
                        state.append_session_entry("message", json!({ "message": assistant_msg }));
                    }
                    internal.assistant_msg_started = false;
                    internal.content_blocks.clear();
                    internal.current_content_idx = 0;
                }

                let (ui_tool_name, _) = internal
                    .pending_tool_calls
                    .remove(call_id)
                    .unwrap_or_else(|| map_tool_for_oopbot_ui(tool_name, &Value::Null));

                let (display_text, is_error) =
                    tool_end_display(status, tool_name, output);

                let details_opt = output.get("details").filter(|v| !v.is_null()).cloned();

                let mut result_payload = json!({
                    "content": [{ "type": "text", "text": display_text }]
                });
                if let Some(ref details) = details_opt {
                    result_payload["details"] = details.clone();
                }

                self.emit(&json!({
                    "type": "tool_execution_end",
                    "toolCallId": call_id,
                    "toolName": ui_tool_name,
                    "isError": is_error,
                    "result": result_payload
                }));

                let mut tool_result_msg = json!({
                    "role": "toolResult",
                    "toolCallId": call_id,
                    "toolName": ui_tool_name,
                    "isError": is_error,
                    "content": [{ "type": "text", "text": display_text }],
                    "timestamp": epoch_ms()
                });
                if let Some(details) = details_opt {
                    tool_result_msg["details"] = details;
                }

                self.emit(&json!({
                    "type": "message_end",
                    "message": tool_result_msg
                }));

                {
                    let mut state = self.ui_state.lock().unwrap_or_else(|e| e.into_inner());
                    state.ui_messages.push(tool_result_msg.clone());
                    state.append_session_entry("message", json!({ "message": tool_result_msg }));
                    if let Some(plugins) = &self.plugins {
                        for (custom_type, data) in
                            plugins.collect_state_entries_for_tool(tool_name, output)
                        {
                            state.append_session_entry(
                                "custom",
                                json!({ "customType": custom_type, "data": data }),
                            );
                        }
                    }
                }

                if let Some(plugins) = &self.plugins {
                    if crate::plugins::is_task_tool_name(tool_name) {
                        if let Some(plugin) = plugins.get_plugin("oopbot-todo") {
                            if let Some(lines) = plugin.render_widget("todos") {
                                self.emit(&json!({
                                    "type": "extension_ui_request",
                                    "id": "todos-widget",
                                    "method": "setWidget",
                                    "widgetKey": "todos",
                                    "widgetLines": lines,
                                    "widgetPlacement": "aboveEditor"
                                }));
                            } else {
                                self.emit(&json!({
                                    "type": "extension_ui_request",
                                    "id": "todos-widget",
                                    "method": "setWidget",
                                    "widgetKey": "todos",
                                    "widgetPlacement": "aboveEditor"
                                }));
                            }
                        }
                    } else if crate::plugins::is_background_tool_name(tool_name) {
                        if let Some(plugin) = plugins.get_plugin("oopbot-background") {
                            if let Some((topic, data)) = plugin.channel_status() {
                                self.emit(&json!({
                                    "type": "oopbot_channel",
                                    "topic": topic,
                                    "data": data
                                }));
                            }
                        }
                    }
                }
            }
            AgentEvent::GuardNotice { text } => {
                // Notice tersimpan Android (SavedNotice): baris guard
                // tampil di timeline dan selamat reload, sama seperti log.
                self.emit(&json!({
                    "type": "extension_ui_request",
                    "id": "guard-notice",
                    "method": "notify",
                    "notifyType": "warning",
                    "message": text
                }));
            }
            AgentEvent::AssistantText { text } => {
                let mut internal = self.internal.lock().unwrap_or_else(|e| e.into_inner());
                if !internal.assistant_msg_started {
                    self.emit(&json!({
                        "type": "message_start",
                        "message": {
                            "role": "assistant",
                            "content": [],
                            "timestamp": internal.step_start_ms
                        }
                    }));
                    internal.assistant_msg_started = true;
                }

                let idx = internal.current_content_idx;
                self.emit(&json!({
                    "type": "message_update",
                    "assistantMessageEvent": {
                        "type": "text_start",
                        "contentIndex": idx
                    }
                }));
                self.emit(&json!({
                    "type": "message_update",
                    "assistantMessageEvent": {
                        "type": "text_delta",
                        "contentIndex": idx,
                        "delta": text
                    }
                }));
                self.emit(&json!({
                    "type": "message_update",
                    "assistantMessageEvent": {
                        "type": "text_end",
                        "contentIndex": idx,
                        "content": text
                    }
                }));

                internal.content_blocks.push(json!({
                    "type": "text",
                    "text": text
                }));
                internal.current_content_idx += 1;

                let assistant_msg = json!({
                    "role": "assistant",
                    "content": internal.content_blocks.clone(),
                    "stopReason": "stop",
                    "timestamp": internal.step_start_ms,
                    "durationMs": epoch_ms().saturating_sub(internal.step_start_ms),
                });

                self.emit(&json!({
                    "type": "message_end",
                    "message": assistant_msg
                }));

                {
                    let mut state = self.ui_state.lock().unwrap_or_else(|e| e.into_inner());
                    state.ui_messages.push(assistant_msg.clone());
                    state.append_session_entry("message", json!({ "message": assistant_msg }));
                }

                internal.assistant_msg_started = false;
                internal.content_blocks.clear();
                internal.current_content_idx = 0;
            }
            AgentEvent::TurnEnd {
                steps_count: _,
                duration_ms: _,
                outcome,
            } => {
                {
                    let mut internal = self.internal.lock().unwrap_or_else(|e| e.into_inner());
                    if internal.assistant_msg_started {
                        if !internal.content_blocks.is_empty() {
                            let stop_reason = if *outcome == StepsOutcome::Stopped {
                                "aborted"
                            } else {
                                "stop"
                            };
                            let assistant_msg = json!({
                                "role": "assistant",
                                "content": internal.content_blocks.clone(),
                                "stopReason": stop_reason,
                                "timestamp": internal.step_start_ms,
                                "durationMs": epoch_ms().saturating_sub(internal.step_start_ms),
                            });
                            self.emit(&json!({
                                "type": "message_end",
                                "message": assistant_msg
                            }));
                            let mut state = self.ui_state.lock().unwrap_or_else(|e| e.into_inner());
                            state.ui_messages.push(assistant_msg.clone());
                            state.append_session_entry("message", json!({ "message": assistant_msg }));
                        }
                        internal.assistant_msg_started = false;
                        internal.content_blocks.clear();
                        internal.current_content_idx = 0;
                    }
                }
                self.emit(&json!({ "type": "turn_end" }));
                self.emit(&json!({ "type": "agent_end" }));
                if !self.defer_settled.load(Ordering::SeqCst) {
                    self.emit(&json!({
                        "type": "agent_settled",
                        "aborted": *outcome == StepsOutcome::Stopped
                    }));
                }
            }
        }
    }
}


pub(super) fn reverse_map_tool_name(name: &str) -> &str {
    match name {
        "bash" => "run_shell",
        "read" => "read_file",
        "write" => "write_file",
        "edit" => "edit_file",
        "ls" => "list_dir",
        other => other,
    }
}

