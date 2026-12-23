//! SchedulePlugin — Tool `propose_schedule` untuk mengusulkan jadwal agen ke UI Android,
//! plus `list_schedules`/`cancel_schedule` sebagai cermin jadwal milik sesi ini.
//!
//! Seluruh validasi kalender/cron final, persistensi SQLite, dan registrasi `AlarmManager`
//! tetap berada 100% di sisi Android (`ScheduleRepository` / `AlarmScheduler`). Plugin ini
//! melakukan validasi awal cepat di sisi Rust, mengirim proposal lewat `oopbot_channel`
//! topik `"schedules"`, dan menunggu persetujuan eksplisit user.

use super::Plugin;
use crate::tools::{Tool, ToolRegistry};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

/// Batas waktu tunggu persetujuan user default (5 menit, selaras dengan `RpcApprover`).
pub const DEFAULT_SCHEDULE_PROPOSAL_TIMEOUT_MS: u64 = 300_000;

const MAX_NAME_CHARS: usize = 120;
const MIN_INTERVAL_MINUTES: u64 = 5;
const MAX_INTERVAL_MINUTES: u64 = 525_600;
const MIN_MAX_RUN_MINUTES: u64 = 1;
const MAX_MAX_RUN_MINUTES: u64 = 60;
const DEFAULT_MAX_RUN_MINUTES: u64 = 15;

/// Payload terstruktur proposal jadwal yang dikirim ke Android lewat `oopbot_channel` topik `"schedules"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleProposal {
    pub name: String,
    pub prompt: String,
    pub kind: String,
    pub every_minutes: Option<u64>,
    pub expression: Option<String>,
    pub trigger_at: Option<String>,
    pub timezone: Option<String>,
    pub cwd: Option<String>,
    pub reuse_session: bool,
    pub overlap_policy: String,
    pub misfire_policy: String,
    pub max_run_minutes: u64,
}

impl ScheduleProposal {
    /// Serialisasi payload ke JSON camelCase sesuai kontrak protokol `oopbot_channel` `"schedules"`.
    pub fn to_wire_json(&self) -> Value {
        json!({
            "name": self.name,
            "prompt": self.prompt,
            "kind": self.kind,
            "everyMinutes": self.every_minutes,
            "expression": self.expression,
            "triggerAt": self.trigger_at,
            "timezone": self.timezone,
            "cwd": self.cwd,
            "reuseSession": self.reuse_session,
            "targetChat": if self.reuse_session { "current" } else { "new" },
            "overlapPolicy": self.overlap_policy,
            "misfirePolicy": self.misfire_policy,
            "maxRunMinutes": self.max_run_minutes,
        })
    }
}

/// Hasil evaluasi dan persetujuan proposal dari sisi Android (atau timeout di sisi RPC).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleProposalResult {
    Approved {
        job_id: String,
        next_run_at: Option<i64>,
    },
    Rejected {
        reason: String,
    },
    Invalid {
        error: String,
    },
}

pub type ScheduleProposalCallback = Arc<
    dyn Fn(
            ScheduleProposal,
        )
            -> Pin<Box<dyn Future<Output = Result<ScheduleProposalResult, String>> + Send>>
        + Send
        + Sync,
>;

/// Permintaan baca/batal jadwal milik sesi ini; app Android tetap pemilik DB/alarm dan
/// yang memverifikasi kepemilikan dari file sesi aktif (agen tidak pernah mengirim id sesi).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleManageRequest {
    List,
    Cancel { job_id: String },
}

/// Hasil permintaan baca/batal dari sisi Android.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleManageResult {
    Listed { jobs: Vec<Value> },
    Cancelled { job_id: String, name: String },
    Invalid { error: String },
}

/// Satu jawaban channel `"schedules"`, proposal maupun manajemen, agar pending map RPC satu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleChannelResult {
    Proposal(ScheduleProposalResult),
    Manage(ScheduleManageResult),
}

pub type ScheduleManageCallback = Arc<
    dyn Fn(
            ScheduleManageRequest,
        )
            -> Pin<Box<dyn Future<Output = Result<ScheduleManageResult, String>> + Send>>
        + Send
        + Sync,
>;

#[derive(Default)]
struct SchedulePluginState {
    propose_cb: Mutex<Option<ScheduleProposalCallback>>,
    manage_cb: Mutex<Option<ScheduleManageCallback>>,
    runtime_cwd: Mutex<Option<PathBuf>>,
}

impl SchedulePluginState {
    fn set_propose_handler(&self, cb: ScheduleProposalCallback) {
        let mut lock = self.propose_cb.lock().unwrap_or_else(|e| e.into_inner());
        *lock = Some(cb);
    }

    fn set_manage_handler(&self, cb: ScheduleManageCallback) {
        let mut lock = self.manage_cb.lock().unwrap_or_else(|e| e.into_inner());
        *lock = Some(cb);
    }

    fn set_runtime_cwd(&self, cwd: PathBuf) {
        let mut lock = self.runtime_cwd.lock().unwrap_or_else(|e| e.into_inner());
        *lock = Some(cwd);
    }

    fn propose_handler(&self) -> Option<ScheduleProposalCallback> {
        self.propose_cb
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn manage_handler(&self) -> Option<ScheduleManageCallback> {
        self.manage_cb
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn runtime_cwd(&self) -> Option<PathBuf> {
        self.runtime_cwd
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

pub struct SchedulePlugin {
    state: Arc<SchedulePluginState>,
}

impl Default for SchedulePlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl SchedulePlugin {
    pub fn new() -> Self {
        Self {
            state: Arc::new(SchedulePluginState::default()),
        }
    }

    /// Daftarkan callback pengiriman proposal jadwal ke Android UI via `RpcRuntime`.
    pub fn set_propose_handler(&self, cb: ScheduleProposalCallback) {
        self.state.set_propose_handler(cb);
    }

    /// Daftarkan callback baca/batal jadwal milik sesi ini ke Android UI via `RpcRuntime`.
    pub fn set_manage_handler(&self, cb: ScheduleManageCallback) {
        self.state.set_manage_handler(cb);
    }

    /// Simpan `cwd` runtime RPC untuk validasi awal guardrail `reuseSession` lintas workspace.
    pub fn set_runtime_cwd(&self, cwd: PathBuf) {
        self.state.set_runtime_cwd(cwd);
    }
}

#[async_trait]
impl Plugin for SchedulePlugin {
    fn id(&self) -> &str {
        "oopbot-schedules"
    }

    fn aliases(&self) -> Vec<&'static str> {
        vec!["schedules", "schedule"]
    }

    fn name(&self) -> &str {
        "OOPBoT Schedules"
    }

    fn description(&self) -> &str {
        "Mengusulkan pembuatan jadwal tugas otomatis (`propose_schedule`) melalui persetujuan user di OOPBoT Android, dan membaca/membatalkan jadwal milik sesi ini (`list_schedules`/`cancel_schedule`)."
    }

    fn register_tools(&self, registry: &mut ToolRegistry) {
        registry.register(Box::new(ProposeScheduleTool {
            state: Arc::clone(&self.state),
        }));
        registry.register(Box::new(ListSchedulesTool {
            state: Arc::clone(&self.state),
        }));
        registry.register(Box::new(CancelScheduleTool {
            state: Arc::clone(&self.state),
        }));
    }

    fn system_prompt_append(&self) -> Option<String> {
        Some(
            "## Scheduled Tasks Guidelines\n\
            - When the user asks for reminders, periodic checks, or scheduled tasks (one-shot, interval, or cron), use `propose_schedule` with structured parameters instead of creating a manual cron job or background shell loop.\n\
            - Always choose `targetChat` deliberately:\n\
              - `\"current\"`: run the schedule inside this chat (continuing the active agent/conversation context; ideal for follow-ups, chat-specific reminders, or tasks needing this chat history; only allowed when `cwd` matches the active chat workspace).\n\
              - `\"new\"`: open a clean new chat session for every run (ideal for standalone periodic reports, isolated checks, or schedules targeting another workspace).\n\
            - Every proposal requires explicit user approval on an approval card in the OOPBoT Android UI. If the user rejects a proposal (`status: \"rejected\"`), respect their decision and do not retry the same call unless asked to revise."
                .to_string(),
        )
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

pub struct ProposeScheduleTool {
    state: Arc<SchedulePluginState>,
}

fn normalize_path_for_compare(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed == "/" {
        "/"
    } else {
        trimmed.trim_end_matches('/')
    }
}

fn optional_non_empty_str(args: &Value, key: &str) -> Result<Option<String>, String> {
    let val = &args[key];
    if val.is_null() {
        return Ok(None);
    }
    let s = val
        .as_str()
        .ok_or_else(|| format!("argumen '{}' harus berupa string", key))?
        .trim();
    if s.is_empty() {
        Ok(None)
    } else {
        Ok(Some(s.to_string()))
    }
}

fn optional_non_empty_str_alias(
    args: &Value,
    canonical: &str,
    alias: &str,
    case_insensitive_compare: bool,
) -> Result<Option<String>, String> {
    let a = optional_non_empty_str(args, canonical)?;
    let b = optional_non_empty_str(args, alias)?;
    match (a, b) {
        (Some(v1), Some(v2)) => {
            let same = if case_insensitive_compare {
                v1.eq_ignore_ascii_case(&v2)
            } else {
                v1 == v2
            };
            if !same {
                return Err(format!(
                    "argumen '{}' dan '{}' saling bertentangan",
                    canonical, alias
                ));
            }
            Ok(Some(v1))
        }
        (Some(v), None) | (None, Some(v)) => Ok(Some(v)),
        (None, None) => Ok(None),
    }
}

fn parse_u64_in_range(args: &Value, key: &str, min: u64, max: u64) -> Result<Option<u64>, String> {
    let val = &args[key];
    if val.is_null() {
        return Ok(None);
    }
    let Some(n) = val.as_u64() else {
        return Err(format!(
            "argumen '{}' harus berupa bilangan bulat antara {} dan {}",
            key, min, max
        ));
    };
    if !(min..=max).contains(&n) {
        return Err(format!(
            "argumen '{}' di luar rentang {}..={} (diberikan: {})",
            key, min, max, n
        ));
    }
    Ok(Some(n))
}

fn parse_u64_in_range_alias(
    args: &Value,
    canonical: &str,
    alias: &str,
    min: u64,
    max: u64,
) -> Result<Option<u64>, String> {
    let a = parse_u64_in_range(args, canonical, min, max)?;
    let b = parse_u64_in_range(args, alias, min, max)?;
    match (a, b) {
        (Some(v1), Some(v2)) if v1 != v2 => Err(format!(
            "argumen '{}' dan '{}' saling bertentangan",
            canonical, alias
        )),
        (Some(v), _) | (None, Some(v)) => Ok(Some(v)),
        (None, None) => Ok(None),
    }
}

fn parse_target_chat_key(args: &Value, key: &str) -> Result<Option<bool>, String> {
    let val = &args[key];
    if val.is_null() {
        return Ok(None);
    }
    let raw = val.as_str().ok_or_else(|| {
        format!(
            "argumen '{}' harus berupa string ('current' atau 'new')",
            key
        )
    })?;
    match raw.trim().to_ascii_lowercase().as_str() {
        "current" => Ok(Some(true)),
        "new" => Ok(Some(false)),
        _ => Err(format!(
            "argumen '{}' tidak valid: '{}' (harus 'current' atau 'new')",
            key, raw
        )),
    }
}

fn parse_optional_bool_key(args: &Value, key: &str) -> Result<Option<bool>, String> {
    let val = &args[key];
    if val.is_null() {
        return Ok(None);
    }
    val.as_bool()
        .map(Some)
        .ok_or_else(|| format!("argumen '{}' harus berupa boolean", key))
}

fn parse_proposal_args(
    args: &Value,
    runtime_cwd: Option<&PathBuf>,
) -> Result<ScheduleProposal, String> {
    let name = args["name"]
        .as_str()
        .ok_or_else(|| "argumen 'name' wajib berupa string".to_string())?
        .trim()
        .to_string();
    if name.is_empty() {
        return Err("argumen 'name' tidak boleh kosong".to_string());
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(format!(
            "argumen 'name' maksimal {} karakter",
            MAX_NAME_CHARS
        ));
    }

    let prompt = args["prompt"]
        .as_str()
        .ok_or_else(|| "argumen 'prompt' wajib berupa string".to_string())?
        .trim()
        .to_string();
    if prompt.is_empty() {
        return Err("argumen 'prompt' tidak boleh kosong".to_string());
    }

    let kind = args["kind"]
        .as_str()
        .ok_or_else(|| "argumen 'kind' wajib berupa 'interval', 'cron', atau 'once'".to_string())?
        .trim()
        .to_ascii_lowercase();
    if !matches!(kind.as_str(), "interval" | "cron" | "once") {
        return Err(format!(
            "argumen 'kind' tidak valid: '{}' (harus 'interval', 'cron', atau 'once')",
            kind
        ));
    }

    let every_minutes = parse_u64_in_range_alias(
        args,
        "everyMinutes",
        "every_minutes",
        MIN_INTERVAL_MINUTES,
        MAX_INTERVAL_MINUTES,
    )?;
    let expression = optional_non_empty_str(args, "expression")?;
    let trigger_at = optional_non_empty_str_alias(args, "triggerAt", "trigger_at", false)?;

    match kind.as_str() {
        "interval" => {
            if every_minutes.is_none() {
                return Err(format!(
                    "argumen 'everyMinutes' ({}..={}) wajib diisi untuk kind 'interval'",
                    MIN_INTERVAL_MINUTES, MAX_INTERVAL_MINUTES
                ));
            }
        }
        "cron" => {
            if expression.is_none() {
                return Err("argumen 'expression' wajib diisi untuk kind 'cron'".to_string());
            }
        }
        "once" => {
            if trigger_at.is_none() {
                return Err(
                    "argumen 'triggerAt' (ISO-8601) wajib diisi untuk kind 'once'".to_string(),
                );
            }
        }
        _ => unreachable!(),
    }

    let timezone = optional_non_empty_str(args, "timezone")?;

    let cwd = match optional_non_empty_str(args, "cwd")? {
        Some(c) if c == "." => None,
        Some(c) => Some(normalize_path_for_compare(&c).to_string()),
        None => None,
    };

    let target_chat_camel = parse_target_chat_key(args, "targetChat")?;
    let target_chat_snake = parse_target_chat_key(args, "target_chat")?;
    let target_chat = match (target_chat_camel, target_chat_snake) {
        (Some(a), Some(b)) if a != b => {
            return Err("argumen 'targetChat' dan 'target_chat' saling bertentangan".to_string());
        }
        (Some(v), _) | (None, Some(v)) => Some(v),
        (None, None) => None,
    };

    let reuse_session_camel = parse_optional_bool_key(args, "reuseSession")?;
    let reuse_session_snake = parse_optional_bool_key(args, "reuse_session")?;
    let reuse_session_arg = match (reuse_session_camel, reuse_session_snake) {
        (Some(a), Some(b)) if a != b => {
            return Err(
                "argumen 'reuseSession' dan 'reuse_session' saling bertentangan".to_string(),
            );
        }
        (Some(v), _) | (None, Some(v)) => Some(v),
        (None, None) => None,
    };

    if let (Some(tc), Some(rs)) = (target_chat, reuse_session_arg) {
        if tc != rs {
            return Err(
                "argumen 'targetChat' dan 'reuseSession' saling bertentangan".to_string(),
            );
        }
    }
    let reuse_session = target_chat.or(reuse_session_arg).unwrap_or(false);

    if reuse_session {
        if let (Some(explicit_cwd), Some(rt_cwd)) = (cwd.as_deref(), runtime_cwd) {
            let rt_str = rt_cwd.to_string_lossy();
            if normalize_path_for_compare(explicit_cwd) != normalize_path_for_compare(&rt_str) {
                return Err(
                    "targetChat='current' (reuseSession) cannot be true when cwd differs from the current chat workspace"
                        .to_string(),
                );
            }
        }
    }

    let overlap_policy =
        match optional_non_empty_str_alias(args, "overlapPolicy", "overlap_policy", true)? {
            None => "skip".to_string(),
            Some(v) => {
                let lower = v.to_ascii_lowercase();
                if !matches!(lower.as_str(), "skip" | "queue") {
                    return Err(format!(
                        "argumen 'overlapPolicy' tidak valid: '{}' (harus 'skip' atau 'queue')",
                        v
                    ));
                }
                lower
            }
        };

    let misfire_policy =
        match optional_non_empty_str_alias(args, "misfirePolicy", "misfire_policy", true)? {
            None => "skip".to_string(),
            Some(v) => {
                let lower = v.to_ascii_lowercase();
                if !matches!(lower.as_str(), "skip" | "run_once") {
                    return Err(format!(
                        "argumen 'misfirePolicy' tidak valid: '{}' (harus 'skip' atau 'run_once')",
                        v
                    ));
                }
                lower
            }
        };

    let max_run_minutes = parse_u64_in_range_alias(
        args,
        "maxRunMinutes",
        "max_run_minutes",
        MIN_MAX_RUN_MINUTES,
        MAX_MAX_RUN_MINUTES,
    )?
    .unwrap_or(DEFAULT_MAX_RUN_MINUTES);

    Ok(ScheduleProposal {
        name,
        prompt,
        kind: kind.clone(),
        every_minutes: if kind == "interval" {
            every_minutes
        } else {
            None
        },
        expression: if kind == "cron" { expression } else { None },
        trigger_at: if kind == "once" { trigger_at } else { None },
        timezone,
        cwd,
        reuse_session,
        overlap_policy,
        misfire_policy,
        max_run_minutes,
    })
}

#[async_trait]
impl Tool for ProposeScheduleTool {
    fn name(&self) -> &'static str {
        "propose_schedule"
    }

    fn description(&self) -> &'static str {
        "Propose a new scheduled agent task (interval, cron, or one-shot) targeting either the active chat (`targetChat='current'`) or a fresh chat (`targetChat='new'`), presented on an approval card in the OOPBoT Android UI before saving."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Short schedule name (max 120 characters)."
                },
                "prompt": {
                    "type": "string",
                    "description": "Prompt instructions the agent executes when the schedule triggers."
                },
                "kind": {
                    "type": "string",
                    "enum": ["interval", "cron", "once"],
                    "description": "Schedule type: `interval` (repeats every N minutes), `cron` (5-field POSIX or @hourly/@daily/@weekly macro), or `once` (one-shot)."
                },
                "targetChat": {
                    "type": "string",
                    "enum": ["current", "new"],
                    "description": "Execution target: `current` to send the prompt back into this chat (continuing active agent/chat context; only allowed when `cwd` matches the active chat workspace), or `new` to open a clean new chat session for every run."
                },
                "everyMinutes": {
                    "type": "integer",
                    "description": "Required for `kind='interval'`. Repeat interval in minutes (5 to 525600)."
                },
                "expression": {
                    "type": "string",
                    "description": "Required for `kind='cron'`. 5-field POSIX cron expression (e.g., \"0 8 * * *\") or macro (@hourly, @daily, @midnight, @weekly, @monthly, @yearly, @annually)."
                },
                "triggerAt": {
                    "type": "string",
                    "description": "Required for `kind='once'`. Future ISO-8601 trigger timestamp (e.g., \"2026-12-02T08:00:00+07:00\" or \"2026-12-02T08:00:00Z\")."
                },
                "timezone": {
                    "type": "string",
                    "description": "Optional IANA timezone ID (e.g., \"Asia/Jakarta\"). Defaults to the Android device timezone."
                },
                "cwd": {
                    "type": "string",
                    "description": "Optional absolute path of a registered workspace; omit to use the current chat workspace."
                },
                "overlapPolicy": {
                    "type": "string",
                    "enum": ["skip", "queue"],
                    "description": "Optional (default \"skip\"). When a previous run is still active (including waiting for a free run slot): `skip` drops the trigger and records it Skipped; `queue` merges extra triggers into ONE follow-up run after the current run (merged triggers are recorded as coalesced, not queued one by one)."
                },
                "misfirePolicy": {
                    "type": "string",
                    "enum": ["skip", "run_once"],
                    "description": "Optional (default \"skip\"). When a trigger is missed past the grace window (5 minutes with exact alarms, 20 minutes inexact, judged when the trigger is claimed): `skip` records it Missed; `run_once` runs once late then jumps to the next future trigger — missed triggers are not replayed one by one."
                },
                "maxRunMinutes": {
                    "type": "integer",
                    "description": "Optional (default 15). Maximum duration per run in minutes (1 to 60)."
                }
            },
            "required": ["name", "prompt", "kind", "targetChat"]
        })
    }

    fn preview(&self, args: &Value) -> String {
        let kind = args["kind"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("schedule");
        let name = args["name"].as_str().map(str::trim).unwrap_or("");
        if name.is_empty() {
            format!("propose_schedule ({})", kind)
        } else {
            let truncated: String = name.chars().take(60).collect();
            let suffix = if name.chars().count() > 60 { "..." } else { "" };
            format!("propose_schedule ({}): {}{}", kind, truncated, suffix)
        }
    }

    async fn execute(&self, args: &Value) -> Result<Value, String> {
        let runtime_cwd = self.state.runtime_cwd();
        let proposal = parse_proposal_args(args, runtime_cwd.as_ref())?;
        let target_chat = if proposal.reuse_session {
            "current"
        } else {
            "new"
        };

        let Some(handler) = self.state.propose_handler() else {
            return Err(
                "Pembuatan jadwal ('propose_schedule') hanya tersedia di aplikasi OOPBoT Android"
                    .to_string(),
            );
        };

        match handler(proposal).await? {
            ScheduleProposalResult::Approved {
                job_id,
                next_run_at,
            } => Ok(json!({
                "status": "approved",
                "jobId": job_id,
                "nextRunAt": next_run_at,
                "targetChat": target_chat,
            })),
            ScheduleProposalResult::Rejected { reason } => Ok(json!({
                "status": "rejected",
                "reason": reason,
            })),
            ScheduleProposalResult::Invalid { error } => Err(error),
        }
    }
}


pub struct ListSchedulesTool {
    state: Arc<SchedulePluginState>,
}

#[async_trait]
impl Tool for ListSchedulesTool {
    fn name(&self) -> &'static str {
        "list_schedules"
    }

    fn description(&self) -> &'static str {
        "List the scheduled tasks this chat owns — schedules created from this chat or bound to run in it — with their ids, kinds, and next run times. Schedules belonging to other chats are not shown; the user sees those in the app's Schedules screen. Use the ids returned here with `cancel_schedule`."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {}
        })
    }

    fn preview(&self, _args: &Value) -> String {
        "list_schedules".to_string()
    }

    async fn execute(&self, _args: &Value) -> Result<Value, String> {
        let Some(handler) = self.state.manage_handler() else {
            return Err(
                "Daftar jadwal ('list_schedules') hanya tersedia di aplikasi OOPBoT Android"
                    .to_string(),
            );
        };
        match handler(ScheduleManageRequest::List).await? {
            ScheduleManageResult::Listed { jobs } => Ok(json!({
                "status": "listed",
                "schedules": jobs,
            })),
            ScheduleManageResult::Cancelled { .. } => {
                Err("Unexpected schedule response for list_schedules".to_string())
            }
            ScheduleManageResult::Invalid { error } => Err(error),
        }
    }
}

pub struct CancelScheduleTool {
    state: Arc<SchedulePluginState>,
}

#[async_trait]
impl Tool for CancelScheduleTool {
    fn name(&self) -> &'static str {
        "cancel_schedule"
    }

    fn description(&self) -> &'static str {
        "Cancel one scheduled task this chat owns, by the `jobId` from `list_schedules`. Only schedules created from this chat or bound to run in it can be cancelled here — a schedule belonging to another chat is refused, and the user can cancel it in the app's Schedules screen. Cancelling deletes the schedule and its run history; it does not stop a run already in progress."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "jobId": {
                    "type": "string",
                    "description": "Id of the schedule to cancel, exactly as returned by `list_schedules`."
                }
            },
            "required": ["jobId"]
        })
    }

    fn preview(&self, args: &Value) -> String {
        match args["jobId"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
            Some(job_id) => format!("cancel_schedule ({})", job_id.chars().take(60).collect::<String>()),
            None => "cancel_schedule".to_string(),
        }
    }

    async fn execute(&self, args: &Value) -> Result<Value, String> {
        let job_id = optional_non_empty_str_alias(args, "jobId", "job_id", false)?
            .ok_or_else(|| {
                "argumen 'jobId' wajib diisi dengan id dari list_schedules".to_string()
            })?;
        let Some(handler) = self.state.manage_handler() else {
            return Err(
                "Pembatalan jadwal ('cancel_schedule') hanya tersedia di aplikasi OOPBoT Android"
                    .to_string(),
            );
        };
        match handler(ScheduleManageRequest::Cancel { job_id }).await? {
            ScheduleManageResult::Cancelled { job_id, name } => Ok(json!({
                "status": "cancelled",
                "jobId": job_id,
                "name": name,
            })),
            ScheduleManageResult::Listed { .. } => {
                Err("Unexpected schedule response for cancel_schedule".to_string())
            }
            ScheduleManageResult::Invalid { error } => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::ToolRegistry;

    #[tokio::test]
    async fn cli_mode_without_callback_returns_descriptive_error() {
        let plugin = SchedulePlugin::new();
        let mut reg = ToolRegistry::new();
        plugin.register_tools(&mut reg);
        let tool = reg.get("propose_schedule").unwrap();

        let err = tool
            .execute(&json!({
                "name": "Morning check",
                "prompt": "Check git status",
                "kind": "cron",
                "expression": "0 8 * * *"
            }))
            .await
            .unwrap_err();
        assert!(err.contains("hanya tersedia di aplikasi OOPBoT Android"));
    }

    #[tokio::test]
    async fn validates_required_fields_ranges_and_cross_cwd_reuse_session() {
        let plugin = SchedulePlugin::new();
        plugin.set_runtime_cwd(PathBuf::from("/data/data/com.termux/files/home/app"));
        plugin.set_propose_handler(Arc::new(|_| {
            Box::pin(async {
                Ok(ScheduleProposalResult::Approved {
                    job_id: "j1".into(),
                    next_run_at: Some(12345),
                })
            })
        }));
        let mut reg = ToolRegistry::new();
        plugin.register_tools(&mut reg);
        let tool = reg.get("propose_schedule").unwrap();

        // Blank name / over-long name / blank prompt
        assert!(tool
            .execute(&json!({"name": "   ", "prompt": "hi", "kind": "cron", "expression": "@daily"}))
            .await
            .is_err());
        let long_name = "a".repeat(121);
        assert!(tool
            .execute(&json!({"name": long_name, "prompt": "hi", "kind": "cron", "expression": "@daily"}))
            .await
            .is_err());
        assert!(tool
            .execute(&json!({"name": "ok", "prompt": "  ", "kind": "cron", "expression": "@daily"}))
            .await
            .is_err());

        // Interval bounds
        assert!(tool
            .execute(&json!({"name": "ok", "prompt": "p", "kind": "interval", "everyMinutes": 4}))
            .await
            .is_err());
        assert!(tool
            .execute(&json!({"name": "ok", "prompt": "p", "kind": "interval", "everyMinutes": 525_601}))
            .await
            .is_err());
        assert!(tool
            .execute(&json!({"name": "ok", "prompt": "p", "kind": "interval"}))
            .await
            .is_err());

        // Cron missing expression & Once missing triggerAt
        assert!(tool
            .execute(&json!({"name": "ok", "prompt": "p", "kind": "cron"}))
            .await
            .is_err());
        assert!(tool
            .execute(&json!({"name": "ok", "prompt": "p", "kind": "once"}))
            .await
            .is_err());

        // maxRunMinutes out of bounds
        assert!(tool
            .execute(&json!({"name": "ok", "prompt": "p", "kind": "cron", "expression": "@daily", "maxRunMinutes": 0}))
            .await
            .is_err());
        assert!(tool
            .execute(&json!({"name": "ok", "prompt": "p", "kind": "cron", "expression": "@daily", "maxRunMinutes": 61}))
            .await
            .is_err());

        // reuseSession == true with different cwd must fail fast before wire
        let err = tool
            .execute(&json!({
                "name": "ok",
                "prompt": "p",
                "kind": "interval",
                "everyMinutes": 30,
                "cwd": "/data/data/com.termux/files/home/other",
                "reuseSession": true
            }))
            .await
            .unwrap_err();
        assert!(err.contains("reuseSession"));

        // Same cwd with trailing slash IS allowed with reuseSession == true
        let ok = tool
            .execute(&json!({
                "name": "ok",
                "prompt": "p",
                "kind": "interval",
                "everyMinutes": 30,
                "cwd": "/data/data/com.termux/files/home/app/",
                "reuseSession": true
            }))
            .await
            .unwrap();
        assert_eq!(ok["status"], "approved");
        assert_eq!(ok["jobId"], "j1");
        assert_eq!(ok["nextRunAt"], 12345);
    }

    #[tokio::test]
    async fn maps_approved_rejected_and_invalid_outcomes() {
        let plugin = SchedulePlugin::new();
        let mut reg = ToolRegistry::new();
        plugin.register_tools(&mut reg);
        let tool = reg.get("propose_schedule").unwrap();

        plugin.set_propose_handler(Arc::new(|_| {
            Box::pin(async {
                Ok(ScheduleProposalResult::Rejected {
                    reason: "User declined".into(),
                })
            })
        }));
        let res = tool
            .execute(&json!({"name": "t", "prompt": "p", "kind": "cron", "expression": "0 8 * * *"}))
            .await
            .unwrap();
        assert_eq!(res["status"], "rejected");
        assert_eq!(res["reason"], "User declined");

        plugin.set_propose_handler(Arc::new(|_| {
            Box::pin(async {
                Ok(ScheduleProposalResult::Invalid {
                    error: "Invalid cron expression".into(),
                })
            })
        }));
        let err = tool
            .execute(&json!({"name": "t", "prompt": "p", "kind": "cron", "expression": "bad"}))
            .await
            .unwrap_err();
        assert_eq!(err, "Invalid cron expression");
    }

    #[test]
    fn preview_formats_concise_kind_and_name() {
        let plugin = SchedulePlugin::new();
        let mut reg = ToolRegistry::new();
        plugin.register_tools(&mut reg);
        let tool = reg.get("propose_schedule").unwrap();

        assert_eq!(
            tool.preview(&json!({"kind": "cron", "name": "Morning check"})),
            "propose_schedule (cron): Morning check"
        );
        assert_eq!(
            tool.preview(&json!({"kind": "interval"})),
            "propose_schedule (interval)"
        );
        let long_name = "a".repeat(80);
        let truncated = tool.preview(&json!({"kind": "once", "name": long_name}));
        assert!(truncated.starts_with("propose_schedule (once): "));
        assert!(truncated.ends_with("..."));
    }

    #[tokio::test]
    async fn target_chat_exposes_current_and_new_modes_with_backwards_compat() {
        let plugin = SchedulePlugin::new();
        plugin.set_runtime_cwd(PathBuf::from("/w/app"));
        let captured = Arc::new(Mutex::new(Vec::<ScheduleProposal>::new()));
        let captured_cb = Arc::clone(&captured);
        plugin.set_propose_handler(Arc::new(move |proposal| {
            let captured_inner = Arc::clone(&captured_cb);
            Box::pin(async move {
                captured_inner.lock().unwrap().push(proposal);
                Ok(ScheduleProposalResult::Approved {
                    job_id: "j-target".into(),
                    next_run_at: Some(99_000),
                })
            })
        }));

        let mut reg = ToolRegistry::new();
        plugin.register_tools(&mut reg);
        let tool = reg.get("propose_schedule").unwrap();

        // Schema requires explicit targetChat choice between "current" and "new"
        let schema = tool.parameters();
        let required = schema["required"].as_array().unwrap();
        assert!(required.iter().any(|v| v == "targetChat"));
        assert_eq!(
            schema["properties"]["targetChat"]["enum"],
            json!(["current", "new"])
        );
        let prompt_append = plugin.system_prompt_append().unwrap();
        assert!(prompt_append.contains("targetChat"));
        assert!(prompt_append.contains("\"current\""));
        assert!(prompt_append.contains("\"new\""));

        // targetChat = "current" -> reuse_session = true
        let res_cur = tool
            .execute(&json!({
                "name": "Follow up",
                "prompt": "Check deploy status",
                "kind": "interval",
                "everyMinutes": 15,
                "targetChat": "current"
            }))
            .await
            .unwrap();
        assert_eq!(res_cur["targetChat"], "current");

        // targetChat = "new" -> reuse_session = false
        let res_new = tool
            .execute(&json!({
                "name": "Daily report",
                "prompt": "Summarize git log",
                "kind": "cron",
                "expression": "0 8 * * *",
                "targetChat": "new"
            }))
            .await
            .unwrap();
        assert_eq!(res_new["targetChat"], "new");

        let proposals = captured.lock().unwrap().clone();
        assert_eq!(proposals.len(), 2);
        assert!(proposals[0].reuse_session);
        assert_eq!(proposals[0].to_wire_json()["reuseSession"], true);
        assert_eq!(proposals[0].to_wire_json()["targetChat"], "current");
        assert!(!proposals[1].reuse_session);
        assert_eq!(proposals[1].to_wire_json()["reuseSession"], false);
        assert_eq!(proposals[1].to_wire_json()["targetChat"], "new");

        // Invalid / empty / whitespace targetChat values rejected
        for invalid in ["same", "", "   "] {
            let bad_err = tool
                .execute(&json!({
                    "name": "Bad",
                    "prompt": "p",
                    "kind": "cron",
                    "expression": "@daily",
                    "targetChat": invalid
                }))
                .await
                .unwrap_err();
            assert!(bad_err.contains("targetChat"));
        }

        // Conflicting targetChat + reuseSession rejected
        let conflict_err = tool
            .execute(&json!({
                "name": "Conflict",
                "prompt": "p",
                "kind": "cron",
                "expression": "@daily",
                "targetChat": "current",
                "reuseSession": false
            }))
            .await
            .unwrap_err();
        assert!(conflict_err.contains("bertentangan"));

        // targetChat = "current" across different cwd fails fast
        let cross_err = tool
            .execute(&json!({
                "name": "Cross",
                "prompt": "p",
                "kind": "cron",
                "expression": "@daily",
                "cwd": "/w/other",
                "targetChat": "current"
            }))
            .await
            .unwrap_err();
        assert!(cross_err.contains("targetChat='current'"));
    }

    #[tokio::test]
    async fn propose_schedule_accepts_snake_case_aliases_and_rejects_conflicts() {
        let plugin = SchedulePlugin::new();
        let captured = Arc::new(Mutex::new(Vec::<ScheduleProposal>::new()));
        let captured_clone = Arc::clone(&captured);

        plugin.set_propose_handler(Arc::new(move |proposal| {
            let captured_inner = Arc::clone(&captured_clone);
            Box::pin(async move {
                captured_inner.lock().unwrap().push(proposal);
                Ok(ScheduleProposalResult::Approved {
                    job_id: "sched_snake".to_string(),
                    next_run_at: Some(123_000),
                })
            })
        }));

        let mut reg = ToolRegistry::new();
        plugin.register_tools(&mut reg);
        let tool = reg.get("propose_schedule").unwrap();

        let res_interval = tool
            .execute(&json!({
                "name": "Snake interval",
                "prompt": "Check logs",
                "kind": "interval",
                "every_minutes": 15,
                "target_chat": "current",
                "overlap_policy": "queue",
                "misfire_policy": "run_once",
                "max_run_minutes": 20
            }))
            .await
            .unwrap();
        assert_eq!(res_interval["targetChat"], "current");

        let res_once = tool
            .execute(&json!({
                "name": "Snake once",
                "prompt": "Ping reminder",
                "kind": "once",
                "trigger_at": "2026-12-02T08:00:00Z",
                "target_chat": "new"
            }))
            .await
            .unwrap();
        assert_eq!(res_once["targetChat"], "new");

        let proposals = captured.lock().unwrap().clone();
        assert_eq!(proposals.len(), 2);
        assert_eq!(proposals[0].every_minutes, Some(15));
        assert!(proposals[0].reuse_session);
        assert_eq!(proposals[0].overlap_policy, "queue");
        assert_eq!(proposals[0].misfire_policy, "run_once");
        assert_eq!(proposals[0].max_run_minutes, 20);
        assert_eq!(
            proposals[1].trigger_at.as_deref(),
            Some("2026-12-02T08:00:00Z")
        );
        assert!(!proposals[1].reuse_session);

        // Conflicting camelCase + snake_case values must be rejected
        for bad in [
            json!({
                "name": "Conflict target",
                "prompt": "p",
                "kind": "cron",
                "expression": "@daily",
                "targetChat": "current",
                "target_chat": "new"
            }),
            json!({
                "name": "Conflict interval",
                "prompt": "p",
                "kind": "interval",
                "everyMinutes": 10,
                "every_minutes": 20,
                "targetChat": "new"
            }),
            json!({
                "name": "Conflict overlap",
                "prompt": "p",
                "kind": "cron",
                "expression": "@daily",
                "targetChat": "new",
                "overlapPolicy": "skip",
                "overlap_policy": "queue"
            }),
        ] {
            let err = tool.execute(&bad).await.unwrap_err();
            assert!(err.contains("bertentangan"), "err: {err}");
        }
    }

    #[tokio::test]
    async fn list_and_cancel_tools_map_outcomes_and_require_callback() {
        // Tanpa callback (CLI): error deskriptif, bukan hang.
        let plugin = SchedulePlugin::new();
        let mut reg = ToolRegistry::new();
        plugin.register_tools(&mut reg);
        let list = reg.get("list_schedules").unwrap();
        let cancel = reg.get("cancel_schedule").unwrap();
        assert!(list.execute(&json!({})).await.unwrap_err().contains("Android"));
        assert!(cancel
            .execute(&json!({"jobId": "job-1"}))
            .await
            .unwrap_err()
            .contains("Android"));
        // jobId hilang/kosong ditolak sebelum callback apa pun.
        assert!(cancel.execute(&json!({})).await.unwrap_err().contains("jobId"));
        assert!(cancel
            .execute(&json!({"jobId": "  "}))
            .await
            .unwrap_err()
            .contains("jobId"));

        let seen = Arc::new(Mutex::new(Vec::<ScheduleManageRequest>::new()));
        let seen_cb = Arc::clone(&seen);
        plugin.set_manage_handler(Arc::new(move |request| {
            let seen_cb = Arc::clone(&seen_cb);
            Box::pin(async move {
                seen_cb.lock().unwrap().push(request.clone());
                Ok(match request {
                    ScheduleManageRequest::List => ScheduleManageResult::Listed {
                        jobs: vec![json!({"jobId": "job-1", "name": "Mine"})],
                    },
                    ScheduleManageRequest::Cancel { job_id } if job_id == "job-1" => {
                        ScheduleManageResult::Cancelled {
                            job_id,
                            name: "Mine".to_string(),
                        }
                    }
                    ScheduleManageRequest::Cancel { .. } => ScheduleManageResult::Invalid {
                        error: "No schedule with that id belongs to this chat".to_string(),
                    },
                })
            })
        }));

        let listed = list.execute(&json!({})).await.unwrap();
        assert_eq!(listed["status"], "listed");
        assert_eq!(listed["schedules"][0]["jobId"], "job-1");

        let cancelled = cancel.execute(&json!({"job_id": "job-1"})).await.unwrap();
        assert_eq!(cancelled["status"], "cancelled");
        assert_eq!(cancelled["name"], "Mine");

        // Penolakan app (mis. jadwal sesi lain) diteruskan sebagai error mengajar.
        let err = cancel
            .execute(&json!({"jobId": "job-other"}))
            .await
            .unwrap_err();
        assert!(err.contains("belongs to this chat"), "err: {err}");
        assert_eq!(seen.lock().unwrap().len(), 3);
    }
}
