//! SchedulePlugin — Tool `propose_schedule` untuk mengusulkan jadwal agen ke UI Android.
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

#[derive(Default)]
struct SchedulePluginState {
    propose_cb: Mutex<Option<ScheduleProposalCallback>>,
    runtime_cwd: Mutex<Option<PathBuf>>,
}

impl SchedulePluginState {
    fn set_propose_handler(&self, cb: ScheduleProposalCallback) {
        let mut lock = self.propose_cb.lock().unwrap_or_else(|e| e.into_inner());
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
        "Mengusulkan pembuatan jadwal tugas otomatis (`propose_schedule`) melalui persetujuan user di OOPBoT Android."
    }

    fn register_tools(&self, registry: &mut ToolRegistry) {
        registry.register(Box::new(ProposeScheduleTool {
            state: Arc::clone(&self.state),
        }));
    }

    fn system_prompt_append(&self) -> Option<String> {
        Some(
            "## Scheduled Tasks Guidelines\n\
            - Ketika user meminta pengingat, pengecekan berkala, atau tugas terjadwal (sekali jalan, interval, atau cron), gunakan tool `propose_schedule` dengan parameter terstruktur daripada membuat cron atau loop shell latar belakang sendiri.\n\
            - Selalu pilih `targetChat` secara sadar sesuai kebutuhan:\n\
              - `\"current\"`: jalankan jadwal di chat ini sendiri (melanjutkan konteks agen dan percakapan saat ini; cocok untuk follow-up, pengingat terkait obrolan ini, atau tugas yang membutuhkan riwayat chat ini; hanya diizinkan bila `cwd` sama dengan workspace chat aktif).\n\
              - `\"new\"`: selalu buka sesi chat baru yang bersih tiap kali jadwal berjalan (cocok untuk laporan berkala mandiri, pengecekan terisolasi, atau jadwal di workspace lain).\n\
            - Setiap proposal melalui persetujuan eksplisit user di kartu UI OOPBoT Android. Hormati keputusan user apabila proposal ditolak (`status: \"rejected\"`) tanpa mengulang panggilan yang sama kecuali user meminta revisi."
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

    let every_minutes =
        parse_u64_in_range(args, "everyMinutes", MIN_INTERVAL_MINUTES, MAX_INTERVAL_MINUTES)?;
    let expression = optional_non_empty_str(args, "expression")?;
    let trigger_at = optional_non_empty_str(args, "triggerAt")?;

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

    let target_chat = {
        let val = &args["targetChat"];
        if val.is_null() {
            None
        } else {
            let raw = val.as_str().ok_or_else(|| {
                "argumen 'targetChat' harus berupa string ('current' atau 'new')".to_string()
            })?;
            match raw.trim().to_ascii_lowercase().as_str() {
                "current" => Some(true),
                "new" => Some(false),
                _ => {
                    return Err(format!(
                        "argumen 'targetChat' tidak valid: '{}' (harus 'current' atau 'new')",
                        raw
                    ))
                }
            }
        }
    };

    let reuse_session_arg = if args["reuseSession"].is_null() {
        None
    } else {
        Some(
            args["reuseSession"]
                .as_bool()
                .ok_or_else(|| "argumen 'reuseSession' harus berupa boolean".to_string())?,
        )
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

    let overlap_policy = match optional_non_empty_str(args, "overlapPolicy")? {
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

    let misfire_policy = match optional_non_empty_str(args, "misfirePolicy")? {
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

    let max_run_minutes =
        parse_u64_in_range(args, "maxRunMinutes", MIN_MAX_RUN_MINUTES, MAX_MAX_RUN_MINUTES)?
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
        "Usulkan pembuatan jadwal agen baru (interval, cron, atau sekali jalan) yang dapat diarahkan ke chat saat ini (`targetChat='current'`) atau ke chat baru (`targetChat='new'`), lalu ditampilkan di kartu persetujuan user OOPBoT Android sebelum disimpan."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Nama singkat jadwal (maksimal 120 karakter)."
                },
                "prompt": {
                    "type": "string",
                    "description": "Instruksi prompt yang akan dijalankan agen ketika jadwal terpicu."
                },
                "kind": {
                    "type": "string",
                    "enum": ["interval", "cron", "once"],
                    "description": "Jenis jadwal: 'interval' (berulang tiap N menit), 'cron' (5-field POSIX atau makro @hourly/@daily/@weekly), atau 'once' (sekali jalan)."
                },
                "targetChat": {
                    "type": "string",
                    "enum": ["current", "new"],
                    "description": "Tempat eksekusi jadwal: 'current' untuk mengirim prompt kembali ke chat ini sendiri (melanjutkan konteks agen/percakapan saat ini; hanya diizinkan bila cwd sama dengan workspace chat aktif), atau 'new' untuk membuka sesi chat baru yang bersih setiap kali jadwal berjalan."
                },
                "everyMinutes": {
                    "type": "integer",
                    "description": "Wajib untuk kind='interval'. Interval pengulangan dalam menit (5 hingga 525600)."
                },
                "expression": {
                    "type": "string",
                    "description": "Wajib untuk kind='cron'. Ekspresi 5-field POSIX (mis. '0 8 * * *') atau makro (@hourly, @daily, @midnight, @weekly, @monthly, @yearly, @annually)."
                },
                "triggerAt": {
                    "type": "string",
                    "description": "Wajib untuk kind='once'. Waktu pemicu ISO-8601 di masa depan (mis. '2026-12-02T08:00:00+07:00' atau '2026-12-02T08:00:00')."
                },
                "timezone": {
                    "type": "string",
                    "description": "Opsional. ID zona waktu IANA (mis. 'Asia/Jakarta'). Default mengikuti zona waktu perangkat Android."
                },
                "cwd": {
                    "type": "string",
                    "description": "Opsional. Path absolut workspace terdaftar; kosongkan untuk memakai workspace chat saat ini."
                },
                "overlapPolicy": {
                    "type": "string",
                    "enum": ["skip", "queue"],
                    "description": "Opsional (default 'skip'). Perilaku bila eksekusi sebelumnya masih berjalan: 'skip' atau 'queue'."
                },
                "misfirePolicy": {
                    "type": "string",
                    "enum": ["skip", "run_once"],
                    "description": "Opsional (default 'skip'). Perilaku bila jadwal terlewat melewati masa tenggang: 'skip' atau 'run_once'."
                },
                "maxRunMinutes": {
                    "type": "integer",
                    "description": "Opsional (default 15). Batas durasi maksimum tiap eksekusi dalam menit (1 hingga 60)."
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
}
