//! State machine runtime RPC (`RpcRuntime`, `ActiveOp`, `QueuedPrompt`, `CoordinatorFinishGuard`),
//! callback plugin (`BackgroundPlugin`, `InteractPlugin`), dialog UI dua arah, dan frame output JSONL.

use super::home_context::with_home_context;
use super::{
    active_branch_entries, default_rpc_system_instruction, init_or_load_session, load_providers,
    PendingApprovals, ProviderEndpoint, RpcApprover, RpcEventSink, RpcUiState, OUTPUT_SINK,
};
use crate::agent::{AgentHarness, WorkspaceTabs};
use crate::common::fs::read_json_file;
use crate::common::skills;
use crate::common::system_dir::{machine_read_path, migrate_machine_entries_best_effort};
use crate::common::BoxError;
use crate::config::ModelCatalog;
use crate::llm::{LlmClient, DEFAULT_GEMINI_BASE_URL};
use crate::plugins::{
    BackgroundPlugin, InteractPlugin, PluginRegistry, ScheduleChannelResult,
    ScheduleManageRequest, ScheduleManageResult, SchedulePlugin, ScheduleProposal,
    ScheduleProposalResult, UiDialogAnswer, UiDialogKind, UiDialogRequest,
    DEFAULT_SCHEDULE_PROPOSAL_TIMEOUT_MS,
};
use crate::tools::{ActivateSkillTool, RecallGetTool, ReceiptStore, ToolRegistry};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

pub type PendingUiRequests =
    Arc<Mutex<HashMap<String, tokio::sync::oneshot::Sender<UiDialogAnswer>>>>;
pub type PendingScheduleRequests =
    Arc<Mutex<HashMap<String, tokio::sync::oneshot::Sender<ScheduleChannelResult>>>>;
pub(super) type ResumeTx = tokio::sync::mpsc::UnboundedSender<(
    QueuedPrompt,
    tokio::sync::watch::Receiver<bool>,
    u64,
)>;

/// R-L2: kegagalan tulis `send_line` dilog satu baris ke stderr agar sink mati
/// terlihat — tapi paling sering 1×/60 dtk (dengan hitungan kumulatif) supaya
/// sink mati tidak membanjiri log. Jam monotonik (bukan wall clock) agar
/// lompatan jam mundur tidak menunda log.
static SEND_LINE_FAIL_ANCHOR: OnceLock<Instant> = OnceLock::new();
/// R-N3: rate limit log per alasan, bukan global — satu alasan yang gagal
/// tidak menekan log alasan lain dalam jendela 60 dtk yang sama.
static SEND_LINE_FAIL_LAST_LOG_SINK_MS: AtomicU64 = AtomicU64::new(SEND_LINE_FAIL_INITIAL_LOG_MS);
static SEND_LINE_FAIL_LAST_LOG_STDOUT_MS: AtomicU64 = AtomicU64::new(SEND_LINE_FAIL_INITIAL_LOG_MS);
static SEND_LINE_FAIL_LAST_LOG_POISONED_MS: AtomicU64 =
    AtomicU64::new(SEND_LINE_FAIL_INITIAL_LOG_MS);
static SEND_LINE_FAIL_LAST_LOG_OTHER_MS: AtomicU64 = AtomicU64::new(SEND_LINE_FAIL_INITIAL_LOG_MS);
static SEND_LINE_FAIL_TOTAL: AtomicU64 = AtomicU64::new(0);
/// Jeda minimum antar baris log kegagalan `send_line` (R-L2).
const SEND_LINE_FAIL_LOG_MIN_INTERVAL_MS: u64 = 60_000;
/// Penanda "belum pernah dilog" untuk bucket log kegagalan (R-L2):
/// kegagalan pertama selalu dilog, berapa pun uptime prosesnya.
const SEND_LINE_FAIL_NEVER_LOGGED: u64 = u64::MAX;
/// Nilai awal tiap bucket log kegagalan (R-T3): sentinel "belum pernah dilog".
/// Tes `send_line_failure_sentinel_wiring_is_locked` mengunci nilai ini —
/// bila diubah ke `0`, kegagalan pertama kembali tertunda sampai uptime 60 dtk.
const SEND_LINE_FAIL_INITIAL_LOG_MS: u64 = SEND_LINE_FAIL_NEVER_LOGGED;

/// Bucket rate-limit log untuk satu alasan kegagalan (R-N3).
fn send_line_failure_last_log(reason: &'static str) -> &'static AtomicU64 {
    match reason {
        "sink" => &SEND_LINE_FAIL_LAST_LOG_SINK_MS,
        "stdout" => &SEND_LINE_FAIL_LAST_LOG_STDOUT_MS,
        "sink-poisoned" => &SEND_LINE_FAIL_LAST_LOG_POISONED_MS,
        _ => &SEND_LINE_FAIL_LAST_LOG_OTHER_MS,
    }
}

/// Apakah kegagalan tulis `send_line` saat ini layak dilog (murni, untuk tes).
fn send_line_failure_should_log(now_ms: u64, last_log_ms: u64) -> bool {
    last_log_ms == SEND_LINE_FAIL_NEVER_LOGGED
        || now_ms.saturating_sub(last_log_ms) >= SEND_LINE_FAIL_LOG_MIN_INTERVAL_MS
}

/// Catat satu kegagalan tulis `send_line` (R-L2) dan kembalikan `false`.
fn report_send_line_failure(reason: &'static str) -> bool {
    let total = SEND_LINE_FAIL_TOTAL.fetch_add(1, Ordering::Relaxed) + 1;
    let now_ms = SEND_LINE_FAIL_ANCHOR
        .get_or_init(Instant::now)
        .elapsed()
        .as_millis() as u64;
    let last_log = send_line_failure_last_log(reason);
    let last = last_log.load(Ordering::Relaxed);
    if send_line_failure_should_log(now_ms, last)
        && last_log
            .compare_exchange(last, now_ms, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    {
        eprintln!(
            "[oopbot-rpc] send_line gagal menulis ({}): kegagalan kumulatif {}",
            reason, total
        );
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueMode {
    OneAtATime,
    All,
}

impl QueueMode {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            QueueMode::OneAtATime => "one-at-a-time",
            QueueMode::All => "all",
        }
    }

    pub(super) fn parse(s: &str) -> Option<Self> {
        match s {
            "one-at-a-time" => Some(QueueMode::OneAtATime),
            "all" => Some(QueueMode::All),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct CustomWakeupMeta {
    pub(super) custom_type: String,
    pub(super) summary: String,
    pub(super) background_task_id: Option<u32>,
}

#[derive(Debug, Clone)]
pub(super) struct QueuedPrompt {
    pub(super) message: String,
    pub(super) images: Vec<(String, String)>,
    pub(super) custom_notice: Option<CustomWakeupMeta>,
}

impl QueuedPrompt {
    pub(super) fn user(message: String, images: Vec<(String, String)>) -> Self {
        Self {
            message,
            images,
            custom_notice: None,
        }
    }

    pub(super) fn wakeup(
        message: String,
        custom_type: String,
        summary: String,
        background_task_id: Option<u32>,
    ) -> Self {
        Self {
            message,
            images: Vec::new(),
            custom_notice: Some(CustomWakeupMeta {
                custom_type,
                summary,
                background_task_id,
            }),
        }
    }

    pub(super) fn background_task_id(&self) -> Option<u32> {
        self.custom_notice
            .as_ref()
            .and_then(|meta| meta.background_task_id)
    }

    pub(super) fn queue_display_text(&self) -> String {
        match &self.custom_notice {
            Some(meta) => meta.summary.clone(),
            None => self.message.clone(),
        }
    }
}

struct PendingUiRequestGuard {
    pending: PendingUiRequests,
    req_id: String,
    active: bool,
}

impl Drop for PendingUiRequestGuard {
    fn drop(&mut self) {
        if self.active {
            let removed = {
                let mut map = self.pending.lock().unwrap_or_else(|e| e.into_inner());
                map.remove(&self.req_id).is_some()
            };
            if removed {
                // M1: the engine berhenti menunggu (timeout/abort) — kartu dialog di
                // Android harus ikut pergi, bukan jadi zombie sampai timer
                // Android-nya sendiri habis. Pola yang sama dengan
                // PendingScheduleRequestGuard di bawah: kirim pembatalan
                // sesudah melepas mutex, supaya jawaban yang datang sesudah
                // kartu pergi tidak lagi disangka diterima.
                RpcRuntime::send_line(&json!({
                    "type": "extension_ui_request",
                    "id": self.req_id,
                    "method": "cancel",
                }));
            }
        }
    }
}

struct PendingScheduleRequestGuard {
    pending: PendingScheduleRequests,
    req_id: String,
    active: bool,
}

impl Drop for PendingScheduleRequestGuard {
    fn drop(&mut self) {
        if self.active {
            let removed = {
                let mut map = self.pending.lock().unwrap_or_else(|e| e.into_inner());
                map.remove(&self.req_id).is_some()
            };
            if removed {
                RpcRuntime::send_channel(
                    "schedules",
                    json!({
                        "kind": "cancel",
                        "requestId": self.req_id,
                    }),
                );
            }
        }
    }
}

pub(super) fn parse_schedule_channel_response(
    data: &Value,
) -> Option<(String, ScheduleChannelResult)> {
    if data["kind"].as_str() != Some("response") {
        return None;
    }
    let req_id = data["requestId"]
        .as_str()
        .or_else(|| data["request_id"].as_str())
        .unwrap_or_default()
        .trim();
    if req_id.is_empty() {
        return None;
    }
    let status = data["status"].as_str().unwrap_or_default();
    let result = match status {
        "approved" => ScheduleChannelResult::Proposal(ScheduleProposalResult::Approved {
            job_id: data["jobId"].as_str().unwrap_or_default().to_string(),
            next_run_at: data["nextRunAt"].as_i64(),
        }),
        "rejected" => ScheduleChannelResult::Proposal(ScheduleProposalResult::Rejected {
            reason: data["error"]
                .as_str()
                .or_else(|| data["reason"].as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("User rejected the schedule proposal")
                .to_string(),
        }),
        "listed" => ScheduleChannelResult::Manage(ScheduleManageResult::Listed {
            jobs: data["jobs"].as_array().cloned().unwrap_or_default(),
        }),
        "cancelled" => ScheduleChannelResult::Manage(ScheduleManageResult::Cancelled {
            job_id: data["jobId"].as_str().unwrap_or_default().to_string(),
            name: data["name"].as_str().unwrap_or_default().to_string(),
        }),
        // "invalid" menolak proposal maupun manajemen; waiter yang tidak cocok
        // jenisnya menolak jawaban ini sebagai tak terduga, bukan menerimanya.
        "invalid" => ScheduleChannelResult::Manage(ScheduleManageResult::Invalid {
            error: data["error"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Invalid schedule request")
                .to_string(),
        }),
        other => ScheduleChannelResult::Manage(ScheduleManageResult::Invalid {
            error: format!("Unexpected schedule response status: '{}'", other),
        }),
    };
    Some((req_id.to_string(), result))
}

pub(super) struct ResumeTxSlotGuard {
    pub(super) slot: Arc<Mutex<Option<ResumeTx>>>,
}

impl Drop for ResumeTxSlotGuard {
    fn drop(&mut self) {
        if let Ok(mut lock) = self.slot.lock() {
            *lock = None;
        }
    }
}

pub(super) enum ActiveOp {
    Idle,
    Streaming {
        cancel_tx: tokio::sync::watch::Sender<bool>,
    },
    Compacting {
        cancel_tx: tokio::sync::watch::Sender<bool>,
    },
}

pub(super) struct RpcMutableState {
    pub(super) session_file: PathBuf,
    pub(super) session_id: String,
    pub(super) session_name: Option<String>,
    pub(super) active_provider: String,
    pub(super) active_model: String,
    pub(super) thinking_level: String,
    pub(super) providers: HashMap<String, ProviderEndpoint>,
    pub(super) catalog: ModelCatalog,
    pub(super) active_op: ActiveOp,
    pub(super) current_op_seq: u64,
    pub(super) next_op_seq: u64,
    pub(super) steering_mode: QueueMode,
    pub(super) follow_up_mode: QueueMode,
    /// Antrean steer yang diketik user (ditampilkan di kartu `STEERING` Android).
    pub(super) steering_queue: VecDeque<QueuedPrompt>,
    /// Antrean follow-up yang diketik user (ditampilkan di kartu `STEERING` Android).
    pub(super) follow_up_queue: VecDeque<QueuedPrompt>,
    /// Antrean internal auto-wakeup sistem (mis. background task selesai).
    /// KONTRAK: TIDAK BOLEH pernah dibocorkan ke `queue_update` atau `clear_queue`!
    pub(super) wakeup_queue: VecDeque<QueuedPrompt>,
    /// ID task background yang wakeup-nya sudah dibatalkan (diobservasi lewat `output`/`wait`/`list`,
    /// atau dibatalkan lewat `kill`/`clear`/`shutdown_all`/`abort`) agar race callback tetap terfilter.
    pub(super) dismissed_bg_wakeups: HashSet<u32>,
    pub(super) resume_queues_after_compact: bool,
    pub(super) auto_compaction_enabled: bool,
    pub(super) auto_retry_enabled: bool,
    pub(super) retry_cancel_tx: Option<tokio::sync::watch::Sender<bool>>,
}

impl RpcMutableState {
    /// Snapshot kanonis antrean user (`steering`, `followUp`) untuk frame `queue_update`.
    /// Gate struktural: antrean user tidak boleh pernah berisi wakeup sistem (`custom_notice.is_some()`).
    pub(super) fn user_queue_snapshot(&self) -> (Vec<String>, Vec<String>) {
        debug_assert!(
            self.steering_queue
                .iter()
                .all(|q| q.custom_notice.is_none()),
            "steering_queue tidak boleh berisi system wakeup"
        );
        debug_assert!(
            self.follow_up_queue
                .iter()
                .all(|q| q.custom_notice.is_none()),
            "follow_up_queue tidak boleh berisi system wakeup"
        );
        let steering = self
            .steering_queue
            .iter()
            .filter(|q| q.custom_notice.is_none())
            .map(QueuedPrompt::queue_display_text)
            .collect();
        let follow_up = self
            .follow_up_queue
            .iter()
            .filter(|q| q.custom_notice.is_none())
            .map(QueuedPrompt::queue_display_text)
            .collect();
        (steering, follow_up)
    }
}

pub(super) struct CoordinatorFinishGuard {
    pub(super) rt: Arc<RpcRuntime>,
    pub(super) op_seq: u64,
    pub(super) armed: bool,
}

impl Drop for CoordinatorFinishGuard {
    fn drop(&mut self) {
        if self.armed {
            {
                let mut m = self.rt.mutable.lock().unwrap_or_else(|e| e.into_inner());
                if matches!(
                    m.active_op,
                    ActiveOp::Streaming { .. } | ActiveOp::Compacting { .. }
                ) && m.current_op_seq == self.op_seq
                {
                    m.active_op = ActiveOp::Idle;
                    m.resume_queues_after_compact = false;
                    m.retry_cancel_tx = None;
                }
            }
            self.rt.defer_settled.store(false, Ordering::SeqCst);
            self.rt.publish_completed_seq(self.op_seq);
        }
    }
}

pub struct RpcRuntime {
    pub cwd: PathBuf,
    pub config_dir: PathBuf,
    /// Instruksi dasar tanpa konteks rumah `.oopbot`; konteks rumah
    /// ditempel ulang dari file tiap sesi dimuat (`refresh_home_context`)
    /// supaya editan user atas `.md` akar tercermin di sesi berikutnya.
    base_system_instruction: String,
    pub plugins: Arc<PluginRegistry>,
    /// Store receipt hasil tool besar di `~/.oopbot/data/results/`
    /// (plan log tahap A); `None` bila config dir bukan rumah `.oopbot`.
    pub(super) receipt_store: Option<Arc<ReceiptStore>>,
    pub agent: AgentHarness,
    pub ui_state: Arc<Mutex<RpcUiState>>,
    pub pending_approvals: PendingApprovals,
    pub pending_ui_requests: PendingUiRequests,
    pub pending_schedule_requests: PendingScheduleRequests,
    pub(super) ui_req_counter: AtomicU64,
    pub(super) schedule_req_counter: AtomicU64,
    pub(super) resume_tx_slot: Arc<Mutex<Option<ResumeTx>>>,
    pub(super) defer_settled: Arc<AtomicBool>,
    pub(super) mutable: Mutex<RpcMutableState>,
    pub(super) completed_seq_tx: tokio::sync::watch::Sender<u64>,
    pub(super) http_scan_lock: tokio::sync::Mutex<()>,
    /// Nama skill teraktivasi sesi ini (isi SKILL.md ditempel ke
    /// instruksi; aktivasi berulang tidak menggandakan).
    pub(super) activated_skills: Arc<Mutex<Vec<String>>>,
    /// Baris receipt skill invalid yang sudah dilaporkan sesi ini
    /// (timeline + guard.log sekali per label+sebab; skill yang
    /// diperbaiki lalu rusak lagi dilaporkan lagi).
    pub(super) reported_invalid_skills: Mutex<HashSet<(String, String)>>,
    /// Notice skill menunggu permukaan timeline: refresh yang
    /// dipanggil tanpa timeline (start, pindah sesi, aktivasi)
    /// mengantre di sini, turn/compaction berikutnya menampilkannya
    /// — receipt tidak hilang hanya karena refresh pertama diam.
    pub(super) pending_skill_notices: Mutex<Vec<String>>,
}

impl RpcRuntime {
    pub(super) fn new_in_dir_with_cwd(
        config_dir: PathBuf,
        cwd: PathBuf,
        session_path: Option<String>,
        system_append: Option<String>,
        extensions: Vec<String>,
    ) -> Result<Self, BoxError> {
        let _ = std::fs::create_dir_all(&config_dir);
        // Migrasi entri mesin root -> system/ sebelum auth/settings
        // dibaca; siapa pun start duluan (host, RPC, CLI) hasilnya sama.
        migrate_machine_entries_best_effort(&config_dir);
        crate::config::store::cleanup_legacy_credential_copies_best_effort(&config_dir);

        let mut tools = ToolRegistry::with_defaults();
        let mut plugins = PluginRegistry::with_defaults();

        // Aktifkan plugin berdasarkan argumen --extension / --plugin
        for ext in &extensions {
            plugins.activate(ext);
        }
        // Selalu aktifkan tool interaksi dua arah (`notify_user` & `ask_user`) pada mode RPC.
        plugins.activate("oopbot-interact");
        plugins.register_active_tools(&mut tools);
        // Receipt + recall_get hanya permukaan persistent berumah
        // `.oopbot`; CLI lean tidak mendaftarkan tool ini sama sekali.
        let receipt_store = ReceiptStore::for_home(&config_dir);
        if let Some(store) = &receipt_store {
            tools.register(Box::new(RecallGetTool::new(Arc::clone(store))));
        }
        // Tool aktivasi skill ber-enum katalog sesi (tahap 2); tanpa
        // skill sah tool tidak didaftarkan. Set aktif dibagi jalur
        // slash/heuristik supaya dedup satu titik.
        let activated_skills: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let skill_catalog = skills::discover(&config_dir, &cwd);
        if !skill_catalog.skills.is_empty() {
            tools.register(Box::new(ActivateSkillTool::new(
                skill_catalog.skills,
                Arc::clone(&activated_skills),
            )));
        }
        if let Some(plugin) = plugins.get_plugin("oopbot-background") {
            if let Some(bg) = plugin
                .as_any()
                .and_then(|a| a.downcast_ref::<BackgroundPlugin>())
            {
                bg.set_status_notifier(Arc::new(|active| {
                    Self::send_channel("background", json!({ "active": active }));
                }));
            }
        }
        let plugins = Arc::new(plugins);

        let mut system_instruction = default_rpc_system_instruction(&cwd, &tools);
        let plugin_system_append = plugins.system_prompt_append();
        if !plugin_system_append.is_empty() {
            system_instruction.push_str("\n\n");
            system_instruction.push_str(&plugin_system_append);
        }
        if let Some(append) = system_append.filter(|s| !s.trim().is_empty()) {
            system_instruction.push_str("\n\n");
            system_instruction.push_str(&append);
        }

        let catalog = ModelCatalog::builtin();
        let mut providers = load_providers(&config_dir, &catalog);

        let settings = read_json_file(&machine_read_path(&config_dir, "settings.json"));
        let mut active_provider = settings["defaultProvider"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("google")
            .to_string();
        let mut active_model = settings["defaultModel"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| catalog.default_model())
            .to_string();
        let requested_thinking = settings["defaultThinkingLevel"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("medium")
            .to_string();
        let auto_compaction_enabled = settings["compaction"]["enabled"].as_bool().unwrap_or(true);
        let auto_retry_enabled = settings["retry"]["enabled"].as_bool().unwrap_or(true);

        // Jika provider default belum terkonfigurasi tetapi provider lain sudah punya key/lokal, pilih yang siap pakai.
        if !providers
            .get(&active_provider)
            .map(|p| p.has_auth)
            .unwrap_or(false)
        {
            if let Some((pid, ep)) = providers
                .iter()
                .find(|(_, p)| p.has_auth && !p.models.is_empty())
            {
                active_provider = pid.clone();
                if !ep.models.iter().any(|m| m.id == active_model) {
                    if let Some(first) = ep.models.first() {
                        active_model = first.id.clone();
                    }
                }
            }
        }

        let (api_key, base_url) = providers
            .get(&active_provider)
            .map(|p| (p.api_key.clone(), p.base_url.clone()))
            .unwrap_or_else(|| (String::new(), DEFAULT_GEMINI_BASE_URL.to_string()));

        let client = LlmClient::new(api_key.clone(), active_model.clone())?;
        client.update_credentials(api_key, Some(base_url));

        // Pastikan google selalu terdaftar di map providers.
        providers
            .entry("google".to_string())
            .or_insert_with(|| ProviderEndpoint {
                name: "Google Gemini (OOPBoT)".to_string(),
                base_url: DEFAULT_GEMINI_BASE_URL.to_string(),
                api: "google-generative-ai".to_string(),
                api_key: String::new(),
                has_auth: false,
                models: catalog.list().to_vec(),
            });

        let loaded = init_or_load_session(&config_dir, &cwd, session_path.as_deref());
        let session_file = loaded.session_file.clone();
        let session_id = loaded.session_id.clone();
        let session_name = loaded.session_name.clone();
        let llm_history = loaded.llm_history.clone();

        let branch_entries = active_branch_entries(&loaded.entries, loaded.leaf_id.as_deref());
        plugins.replay_branch(&branch_entries);

        let pending_approvals: PendingApprovals = Arc::new(Mutex::new(HashMap::new()));
        let pending_ui_requests: PendingUiRequests = Arc::new(Mutex::new(HashMap::new()));
        let pending_schedule_requests: PendingScheduleRequests =
            Arc::new(Mutex::new(HashMap::new()));
        let ui_state = Arc::new(Mutex::new(RpcUiState::from_loaded_session(loaded)));
        let defer_settled = Arc::new(AtomicBool::new(false));

        let mut tabs = WorkspaceTabs::new(&active_model);
        {
            let tab = tabs.active_mut();
            tab.id = session_id.clone();
            tab.model = active_model.clone();
            tab.history = llm_history;
            if let Some(name) = &session_name {
                tab.title = name.clone();
            }
        }

        let sink = RpcEventSink::new(Arc::clone(&ui_state))
            .with_defer_settled(Arc::clone(&defer_settled))
            .with_plugins(Arc::clone(&plugins));
        let approver = RpcApprover::new(Arc::clone(&pending_approvals));
        let mut agent = AgentHarness::with_event_sink_and_tabs(
            "oopbot-rpc",
            client,
            tools,
            Box::new(approver),
            Box::new(sink),
            25,
            tabs,
            None,
        );
        if let Some(store) = &receipt_store {
            store.set_session(&session_id);
            agent.set_receipt_store(Arc::clone(store));
        }
        let base_system_instruction = system_instruction;
        agent.set_system_instruction(with_home_context(&base_system_instruction, &config_dir));

        let (completed_seq_tx, _) = tokio::sync::watch::channel(0u64);
        let mutable = RpcMutableState {
            session_file,
            session_id,
            session_name,
            active_provider,
            active_model,
            thinking_level: requested_thinking.clone(),
            providers,
            catalog,
            active_op: ActiveOp::Idle,
            current_op_seq: 0,
            next_op_seq: 1,
            steering_mode: QueueMode::OneAtATime,
            follow_up_mode: QueueMode::OneAtATime,
            steering_queue: VecDeque::new(),
            follow_up_queue: VecDeque::new(),
            wakeup_queue: VecDeque::new(),
            dismissed_bg_wakeups: HashSet::new(),
            resume_queues_after_compact: false,
            auto_compaction_enabled,
            auto_retry_enabled,
            retry_cancel_tx: None,
        };

        let rt = Self {
            cwd,
            config_dir,
            base_system_instruction,
            plugins,
            receipt_store,
            agent,
            ui_state,
            pending_approvals,
            pending_ui_requests,
            pending_schedule_requests,
            ui_req_counter: AtomicU64::new(1),
            schedule_req_counter: AtomicU64::new(1),
            resume_tx_slot: Arc::new(Mutex::new(None)),
            defer_settled,
            mutable: Mutex::new(mutable),
            completed_seq_tx,
            http_scan_lock: tokio::sync::Mutex::new(()),
            activated_skills,
            reported_invalid_skills: Mutex::new(HashSet::new()),
            pending_skill_notices: Mutex::new(Vec::new()),
        };

        let clamped = rt
            .active_model_info()
            .clamp_thinking_level(&requested_thinking);
        {
            rt.mutable
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .thinking_level = clamped.clone();
        }
        rt.sync_agent_catalog();
        rt.sync_agent_active_model();
        rt.refresh_home_context();
        rt.agent.set_thinking_level(&clamped);
        rt.ensure_session_header();
        Ok(rt)
    }

    /// Muat ulang konteks rumah `.oopbot` dari file akar dan tempelkan ke
    /// instruksi dasar. Dipanggil tiap sesi dimuat (baru/pindah/fork/clone
    /// lewat `apply_loaded_session`) supaya editan user tercermin di sesi
    /// berikutnya tanpa restart proses; cap ditegakkan loader-nya.
    /// Baris receipt skill teraktivasi yang hilang pada refresh ini
    /// (sudah tercatat di guard.log) diantre ke pending notices —
    /// bukan dikembalikan untuk dibuang pemanggil tanpa timeline
    /// (reload sesi sama, aktivasi skill lain: sel hanya-file).
    /// Pemanggil yang punya permukaan timeline men-drain antrean
    /// sekali; baris identik yang belum tampil tidak digandakan.
    pub(super) fn refresh_home_context(&self) {
        let mut instruction =
            with_home_context(&self.base_system_instruction, &self.config_dir);
        // Katalog skill: hanya name+description (progressive disclosure);
        // isi skill teraktivasi ditempel sesudahnya, sekali per nama.
        let catalog = skills::discover(&self.config_dir, &self.cwd);
        // Skill invalid ber-receipt sebab di timeline + guard.log,
        // sekali per label+sebab per sesi — bukan hanya baris
        // katalog system yang tidak dilihat user (falsifier
        // v0.5.47: invalid hilang senyap dari permukaan user).
        {
            let current: HashSet<(String, String)> =
                catalog.invalid.iter().map(skills::invalid_identity).collect();
            let mut reported = self
                .reported_invalid_skills
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            reported.retain(|line| current.contains(line));
            let mut pending = self
                .pending_skill_notices
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for inv in &catalog.invalid {
                let line = skills::invalid_line(inv);
                if reported.insert(skills::invalid_identity(inv)) && !pending.contains(&line) {
                    pending.push(crate::common::guard_receipt::record(line));
                }
            }
        }
        let section = skills::catalog_section(&catalog);
        if !section.is_empty() {
            instruction.push_str("\n\n");
            instruction.push_str(&section);
        }
        let activated = self
            .activated_skills
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        // Skill teraktivasi yang hilang dari katalog / gagal dimuat
        // tidak diam: namanya dicabut dari set dedup (aktivasi
        // berikutnya jujur, bukan "sudah aktif" tanpa isi) dan
        // receipt hilang tercatat sekali — sesudah dicabut refresh
        // berikutnya tidak mengulanginya.
        let mut missing_lines = Vec::new();
        // Cap TOTAL lampiran skill aktif di instruksi sistem (di luar
        // history, tahan compaction): tanpa ini N skill teraktivasi
        // menempel N x 16.000 byte tanpa batas. Urutan aktivasi
        // menentukan prioritas; yang tidak muat dinyatakan berpenanda,
        // bukan diam-diam diklaim terlampir.
        const MAX_ACTIVE_SKILL_ATTACHMENT_BYTES: usize = 32_000;
        let mut attachment_used = 0usize;
        let mut omitted: Vec<String> = Vec::new();
        for name in &activated {
            let loaded = catalog
                .skills
                .iter()
                .find(|s| &s.name == name)
                .map(|skill| (skill, ()));
            match loaded {
                Some((skill, _)) => {
                    // Deklarasi aktif ikut heading (terhitung cap):
                    // badan polos di bawah katalog ber-description
                    // sempit dinilai ulang model sesudah compaction
                    // dan diabaikan walau terlampir (falsifier
                    // v0.5.48); keadaan aktif dinyatakan eksplisit.
                    let heading = format!(
                        "\n\n## Skill aktif: {}\n\n{}\n\n",
                        skill.name,
                        skills::ACTIVE_SKILL_DECLARATION
                    );
                    // Cadangan penanda omitted di dalam cap.
                    let reserve = 256;
                    let budget = MAX_ACTIVE_SKILL_ATTACHMENT_BYTES
                        .saturating_sub(attachment_used + heading.len() + reserve);
                    if budget < 256 {
                        omitted.push(skill.name.clone());
                        // Badan tidak terlampir: dedup dicabut +
                        // receipt, supaya aktivasi ulang jujur
                        // dicoba lagi, bukan dijawab sudah-aktif
                        // di atas isi yang tidak ada (kelas yang
                        // sama dengan skill hilang).
                        self.activated_skills
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .retain(|n| n != name);
                        missing_lines.push(crate::common::guard_receipt::record(
                            skills::missing_line(name, "cap-lampiran"),
                        ));
                        continue;
                    }
                    match skills::load_body_capped(skill, budget) {
                        Some(body) => {
                            attachment_used += heading.len() + body.len();
                            instruction.push_str(&heading);
                            instruction.push_str(&body);
                        }
                        None => {
                            self.activated_skills
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .retain(|n| n != name);
                            missing_lines.push(crate::common::guard_receipt::record(
                                skills::missing_line(name, "gagal-muat"),
                            ));
                        }
                    }
                }
                other => {
                    let sebab = if other.is_none() {
                        "tidak-di-katalog"
                    } else {
                        "gagal-muat"
                    };
                    self.activated_skills
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .retain(|n| n != name);
                    missing_lines.push(crate::common::guard_receipt::record(
                        skills::missing_line(name, sebab),
                    ));
                }
            }
        }
        if !omitted.is_empty() {
            // Penanda sendiri di dalam cadangan 256 byte cap: daftar
            // nama dipotong berlabel hitungan bila tidak muat.
            let mut marker = format!(
                "\n\n[skill aktif tidak ditempel ke instruksi karena cap total {} byte lampiran skill:",
                MAX_ACTIVE_SKILL_ATTACHMENT_BYTES
            );
            let mut shown = 0usize;
            for name in &omitted {
                if marker.len() + name.len() + 24 > 256 {
                    break;
                }
                marker.push(' ');
                marker.push_str(name);
                shown += 1;
            }
            if shown < omitted.len() {
                marker.push_str(&format!(" +{} lagi", omitted.len() - shown));
            }
            marker.push(']');
            instruction.push_str(&marker);
        }
        self.agent.set_system_instruction(instruction);
        if !missing_lines.is_empty() {
            let mut pending = self
                .pending_skill_notices
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for line in missing_lines {
                if !pending.contains(&line) {
                    pending.push(line);
                }
            }
        }
    }

    /// Ambil notice skill terantre untuk ditampilkan di timeline
    /// pemanggil (turn / compaction). Sekali ambil, antrean kosong.
    pub(super) fn drain_skill_notices(&self) -> Vec<String> {
        std::mem::take(
            &mut *self
                .pending_skill_notices
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        )
    }

    /// Bersihkan state skill sesi bila `new_id` sesi yang berbeda.
    /// Muat ulang sesi yang SAMA (mis. sesudah compaction app
    /// memuat ulang sesi aktif) bukan pindah sesi: set aktivasi
    /// dipertahankan supaya badan skill tetap terlampir dan dedup
    /// tetap jujur, bukan hilang diam lalu dijawab sudah-aktif.
    pub(super) fn clear_skill_state_if_session_changed(&self, new_id: &str) -> bool {
        let same = {
            let m = self.mutable.lock().unwrap_or_else(|e| e.into_inner());
            !new_id.is_empty() && m.session_id == new_id
        };
        if same {
            return false;
        }
        self.activated_skills
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.reported_invalid_skills
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        // pending_skill_notices TIDAK dibersihkan: baris di sana
        // receipt yang sudah tercatat (mis. skill hilang terantre
        // saat reload sesi sama) yang belum sempat ditampilkan
        // timeline. Membuangnya saat pindah sesi membuatnya
        // hanya-file di guard.log. Antrean di-drain sekali oleh
        // turn/compaction berikutnya di sesi mana pun; enqueue
        // invalid/hilang mendedup baris identik yang masih
        // pending, jadi reset reported di atas tidak menggandakan.
        true
    }

    /// Aktivasi skill sesi ini: catat nama (dedup), muat ulang instruksi
    /// supaya isi SKILL.md masuk, kembalikan baris receipt aktivasi.
    /// Sudah aktif: baris receipt dedup yang sama dengan jalur tool
    /// (isi tidak digandakan), bukan diam.
    pub(super) fn activate_skill(&self, skill: &skills::Skill, cara: &str) -> Option<String> {
        let already = {
            let mut activated = self
                .activated_skills
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if activated.contains(&skill.name) {
                true
            } else {
                activated.push(skill.name.clone());
                false
            }
        };
        // Refresh menegakkan kejujuran dedup: skill yang hilang dicabut
        // + receipt hilang terantre; jangan klaim aktif/dedup di atas
        // isi kosong. Baris skill ini diambil dari antrean untuk
        // ditampilkan pemanggil sekarang; baris skill LAIN yang ikut
        // tercabut refresh ini tetap terantre untuk turn/compaction
        // berikutnya, bukan dibuang hanya-file.
        self.refresh_home_context();
        let still_active = self
            .activated_skills
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&skill.name);
        if !still_active {
            // Needle persis baris HILANG skill ini: baris invalid
            // pending untuk nama yang sama (`guard: skill invalid
            // nama=…`) tidak boleh terambil menggantikannya — ia
            // tetap terantre untuk drain berikutnya.
            let needle = format!("guard: skill hilang nama={} sebab=", skill.name);
            let mut pending = self
                .pending_skill_notices
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            return pending
                .iter()
                .position(|line| line.starts_with(&needle))
                .map(|idx| pending.remove(idx));
        }
        if already {
            return Some(crate::common::guard_receipt::record(
                skills::dedup_line(skill),
            ));
        }
        Some(crate::common::guard_receipt::record(
            skills::activation_line(skill, cara),
        ))
    }

    pub(super) fn install_plugin_callbacks(self: &Arc<Self>) {
        if let Some(plugin) = self.plugins.get_plugin("oopbot-background") {
            if let Some(bg) = plugin
                .as_any()
                .and_then(|a| a.downcast_ref::<BackgroundPlugin>())
            {
                let weak_rt = Arc::downgrade(self);
                bg.set_completion_notifier(Arc::new(move |evt| {
                    if let Some(rt) = weak_rt.upgrade() {
                        rt.trigger_background_wakeup(evt);
                    }
                }));

                let weak_rt_dismiss = Arc::downgrade(self);
                bg.set_wakeup_dismiss_notifier(Arc::new(move |ids| {
                    if let Some(rt) = weak_rt_dismiss.upgrade() {
                        rt.dismiss_background_wakeups(ids);
                    }
                }));
            }
        }

        if let Some(plugin) = self.plugins.get_plugin("oopbot-interact") {
            if let Some(interact) = plugin
                .as_any()
                .and_then(|a| a.downcast_ref::<InteractPlugin>())
            {
                interact.set_notify_handler(Arc::new(|level, message| {
                    Self::send_line(&json!({
                        "type": "extension_ui_request",
                        "method": "notify",
                        "notifyType": level,
                        "message": message,
                    }))
                }));

                let weak_rt = Arc::downgrade(self);
                interact.set_ask_handler(Arc::new(move |req: UiDialogRequest| {
                    let weak_rt = weak_rt.clone();
                    Box::pin(async move {
                        let Some(rt) = weak_rt.upgrade() else {
                            return Err("Runtime RPC sudah dihentikan".to_string());
                        };
                        rt.request_ui_dialog(req).await
                    })
                }));
            }
        }

        if let Some(plugin) = self.plugins.get_plugin("oopbot-schedules") {
            if let Some(schedules) = plugin
                .as_any()
                .and_then(|a| a.downcast_ref::<SchedulePlugin>())
            {
                schedules.set_runtime_cwd(self.cwd.clone());
                let weak_rt = Arc::downgrade(self);
                schedules.set_propose_handler(Arc::new(move |proposal: ScheduleProposal| {
                    let weak_rt = weak_rt.clone();
                    Box::pin(async move {
                        let Some(rt) = weak_rt.upgrade() else {
                            return Err("Runtime RPC sudah dihentikan".to_string());
                        };
                        rt.request_schedule_proposal(proposal).await
                    })
                }));
                let weak_rt = Arc::downgrade(self);
                schedules.set_manage_handler(Arc::new(move |request: ScheduleManageRequest| {
                    let weak_rt = weak_rt.clone();
                    Box::pin(async move {
                        let Some(rt) = weak_rt.upgrade() else {
                            return Err("Runtime RPC sudah dihentikan".to_string());
                        };
                        rt.request_schedule_manage(request).await
                    })
                }));
            }
        }
    }

    pub(super) async fn request_ui_dialog(
        &self,
        req: UiDialogRequest,
    ) -> Result<UiDialogAnswer, String> {
        let id_num = self.ui_req_counter.fetch_add(1, Ordering::SeqCst);
        let req_id = format!("ui-ask-{}", id_num);
        let (tx, rx) = tokio::sync::oneshot::channel::<UiDialogAnswer>();

        {
            let mut pending = self
                .pending_ui_requests
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            pending.insert(req_id.clone(), tx);
        }
        let mut guard = PendingUiRequestGuard {
            pending: Arc::clone(&self.pending_ui_requests),
            req_id: req_id.clone(),
            active: true,
        };

        let timeout_ms = req.timeout_secs.saturating_mul(1000);
        let payload = match &req.kind {
            UiDialogKind::Confirm { message } => {
                let mut obj = json!({
                    "type": "extension_ui_request",
                    "id": req_id,
                    "method": "confirm",
                    "title": req.title,
                    "timeout": timeout_ms,
                });
                if let Some(msg) = message {
                    obj["message"] = json!(msg);
                }
                obj
            }
            UiDialogKind::Select { options } => json!({
                "type": "extension_ui_request",
                "id": req_id,
                "method": "select",
                "title": req.title,
                "options": options,
                "timeout": timeout_ms,
            }),
            UiDialogKind::Input { placeholder } => {
                let mut obj = json!({
                    "type": "extension_ui_request",
                    "id": req_id,
                    "method": "input",
                    "title": req.title,
                    "timeout": timeout_ms,
                });
                if let Some(ph) = placeholder {
                    obj["placeholder"] = json!(ph);
                }
                obj
            }
            UiDialogKind::Editor { prefill } => {
                let mut obj = json!({
                    "type": "extension_ui_request",
                    "id": req_id,
                    "method": "editor",
                    "title": req.title,
                    "timeout": timeout_ms,
                });
                if let Some(pf) = prefill {
                    obj["prefill"] = json!(pf);
                }
                obj
            }
        };
        Self::send_line(&payload);

        let dur = std::time::Duration::from_secs(req.timeout_secs);
        match tokio::time::timeout(dur, rx).await {
            Ok(Ok(answer)) => {
                guard.active = false;
                Ok(answer)
            }
            Ok(Err(_)) => {
                guard.active = false;
                Err("Koneksi UI terputus saat menunggu jawaban user".to_string())
            }
            Err(_) => Ok(UiDialogAnswer::TimedOut),
        }
    }

    pub(super) async fn request_schedule_proposal(
        &self,
        proposal: ScheduleProposal,
    ) -> Result<ScheduleProposalResult, String> {
        self.request_schedule_proposal_with_timeout(
            proposal,
            std::time::Duration::from_millis(DEFAULT_SCHEDULE_PROPOSAL_TIMEOUT_MS),
        )
        .await
    }

    pub(super) async fn request_schedule_proposal_with_timeout(
        &self,
        proposal: ScheduleProposal,
        timeout: std::time::Duration,
    ) -> Result<ScheduleProposalResult, String> {
        let id_num = self.schedule_req_counter.fetch_add(1, Ordering::SeqCst);
        let req_id = format!("sched-{}", id_num);
        let (tx, rx) = tokio::sync::oneshot::channel::<ScheduleChannelResult>();

        {
            let mut pending = self
                .pending_schedule_requests
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            pending.insert(req_id.clone(), tx);
        }
        let mut guard = PendingScheduleRequestGuard {
            pending: Arc::clone(&self.pending_schedule_requests),
            req_id: req_id.clone(),
            active: true,
        };

        let timeout_ms = timeout.as_millis().min(u64::MAX as u128) as u64;
        Self::send_channel(
            "schedules",
            json!({
                "kind": "propose",
                "requestId": req_id,
                "timeout": timeout_ms,
                "proposal": proposal.to_wire_json(),
            }),
        );

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(ScheduleChannelResult::Proposal(result))) => {
                guard.active = false;
                Ok(result)
            }
            Ok(Ok(ScheduleChannelResult::Manage(ScheduleManageResult::Invalid { error }))) => {
                guard.active = false;
                Ok(ScheduleProposalResult::Invalid { error })
            }
            Ok(Ok(ScheduleChannelResult::Manage(_))) => {
                guard.active = false;
                Err("Jawaban jadwal tak terduga untuk proposal".to_string())
            }
            Ok(Err(_)) => {
                guard.active = false;
                Err("Koneksi UI terputus saat menunggu persetujuan jadwal".to_string())
            }
            Err(_) => Ok(ScheduleProposalResult::Rejected {
                reason: "Timed out waiting for user approval".to_string(),
            }),
        }
    }

    /// Baca/batal jadwal milik sesi ini lewat channel yang sama; app memverifikasi
    /// kepemilikan dari file sesi aktif, jadi tidak ada kartu persetujuan di sini.
    pub(super) async fn request_schedule_manage(
        &self,
        request: ScheduleManageRequest,
    ) -> Result<ScheduleManageResult, String> {
        let id_num = self.schedule_req_counter.fetch_add(1, Ordering::SeqCst);
        let req_id = format!("sched-{}", id_num);
        let (tx, rx) = tokio::sync::oneshot::channel::<ScheduleChannelResult>();

        {
            let mut pending = self
                .pending_schedule_requests
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            pending.insert(req_id.clone(), tx);
        }
        let mut guard = PendingScheduleRequestGuard {
            pending: Arc::clone(&self.pending_schedule_requests),
            req_id: req_id.clone(),
            active: true,
        };

        let payload = match &request {
            ScheduleManageRequest::List => json!({
                "kind": "list",
                "requestId": req_id,
            }),
            ScheduleManageRequest::Cancel { job_id } => json!({
                "kind": "cancel_schedule",
                "requestId": req_id,
                "jobId": job_id,
            }),
        };
        Self::send_channel("schedules", payload);

        // Tanpa kartu persetujuan, jawaban app adalah satu query DB; 30 detik
        // sudah longgar dan timeout-nya error mengajar, bukan rejected diam.
        match tokio::time::timeout(std::time::Duration::from_secs(30), rx).await {
            Ok(Ok(ScheduleChannelResult::Manage(result))) => {
                guard.active = false;
                Ok(result)
            }
            Ok(Ok(ScheduleChannelResult::Proposal(_))) => {
                guard.active = false;
                Err("Jawaban jadwal tak terduga untuk list/cancel".to_string())
            }
            Ok(Err(_)) => {
                guard.active = false;
                Err("Koneksi UI terputus saat menunggu jawaban jadwal".to_string())
            }
            Err(_) => Err(
                "Timed out waiting for the app to answer the schedule request".to_string(),
            ),
        }
    }

    pub(super) fn resolve_schedule_proposal(
        &self,
        request_id: &str,
        result: ScheduleChannelResult,
    ) -> bool {
        let sender = self
            .pending_schedule_requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(request_id);
        if let Some(tx) = sender {
            let _ = tx.send(result);
            true
        } else {
            false
        }
    }

    /// Publikasikan `op_seq` yang selesai secara monoton agar waiter `abort` tidak melewatkan sequence akibat interleaving.
    pub(super) fn publish_completed_seq(&self, seq: u64) {
        self.completed_seq_tx.send_if_modified(|cur| {
            if seq > *cur {
                *cur = seq;
                true
            } else {
                false
            }
        });
    }

    /// Akses thread-safe ke map approval yang sedang menunggu konfirmasi UI.
    pub fn pending_approvals(&self) -> PendingApprovals {
        Arc::clone(&self.pending_approvals)
    }

    /// Selesaikan permintaan approval tool dengan id tertentu.
    /// Mengembalikan `true` bila request id ditemukan dan notifikasi terkirim, `false` jika tidak.
    pub fn resolve_tool_approval(&self, req_id: &str, approved: bool) -> bool {
        if let Some(sender) = self
            .pending_approvals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(req_id)
        {
            let _ = sender.send(approved);
            true
        } else {
            false
        }
    }

    /// Pancarkan event widget aktif (misal checklist Todo) dan status channel plugin ke antarmuka aplikasi Android via RPC JSONL.
    pub fn emit_active_widgets(&self) {
        for plugin in self.plugins.active_plugins() {
            if plugin.id() == "oopbot-todo" {
                if let Some(lines) = plugin.render_widget("todos") {
                    Self::send_line(&json!({
                        "type": "extension_ui_request",
                        "id": "todos-widget",
                        "method": "setWidget",
                        "widgetKey": "todos",
                        "widgetLines": lines,
                        "widgetPlacement": "aboveEditor"
                    }));
                } else {
                    Self::send_line(&json!({
                        "type": "extension_ui_request",
                        "id": "todos-widget",
                        "method": "setWidget",
                        "widgetKey": "todos",
                        "widgetPlacement": "aboveEditor"
                    }));
                }
            }
            if let Some((topic, data)) = plugin.channel_status() {
                Self::send_channel(topic, data);
            }
        }
        if self.plugins.is_active("oopbot-subagents") {
            Self::send_channel("subagents", json!({ "runs": [], "standingAside": false }));
        }
    }

    /// Kirim pesan dua arah pada OOPBoT channel: `{"type": "oopbot_channel", "topic": ..., "data": ...}`
    pub fn send_channel(topic: &str, data: Value) {
        Self::send_line(&json!({
            "type": "oopbot_channel",
            "topic": topic,
            "data": data,
        }));
    }

    /// Tulis satu baris JSON ke channel host. Mengembalikan `true` bila bytes
    /// tertulis + ter-flush (R5) — sebelumnya kegagalan tulis ditelan
    /// (`let _ =`), sehingga `notify_user` mengklaim terkirim padahal tidak.
    /// Kegagalan tulis dilog satu baris rate-limited (R-L2). Sink yang
    /// terkonfigurasi tapi lock-nya poisoned mengembalikan `false` (R-I1),
    /// bukan jatuh ke stdout — host membaca sink, bukan stdout. Begitu juga
    /// bila baca `OUTPUT_SINK` sendiri gagal (RwLock poisoned, R-I3).
    pub fn send_line(value: &Value) -> bool {
        if let Ok(line) = serde_json::to_string(value) {
            let Ok(lock) = OUTPUT_SINK.read() else {
                // R-I3: baca OUTPUT_SINK gagal (RwLock poisoned) — jangan
                // jatuh ke stdout; laporkan dan kembalikan `false` seperti
                // R-I1. Jalur ini teoretis (`set_output_sink` praktis tidak
                // bisa panic), tapi invarian "gagal baca sink = gagal tulis"
                // kini tertutup, bukan utang.
                return report_send_line_failure("sink-read-poisoned");
            };
            if let Some(sink) = lock.as_ref() {
                if let Ok(mut writer) = sink.lock() {
                    if writeln!(writer, "{}", line).is_ok() && writer.flush().is_ok() {
                        return true;
                    }
                    return report_send_line_failure("sink");
                }
                // R-I1: sink terkonfigurasi tapi lock-nya poisoned.
                return report_send_line_failure("sink-poisoned");
            }
            let mut out = io::stdout().lock();
            if writeln!(out, "{}", line).is_ok() && out.flush().is_ok() {
                return true;
            }
            return report_send_line_failure("stdout");
        }
        report_send_line_failure("serialize")
    }

    pub(super) fn send_response(id: &str, command: &str, data: Value) {
        Self::send_line(&json!({
            "type": "response",
            "id": id,
            "command": command,
            "success": true,
            "data": data,
        }));
    }

    pub(super) fn send_error(id: &str, command: &str, error: &str) {
        Self::send_line(&json!({
            "type": "response",
            "id": id,
            "command": command,
            "success": false,
            "error": error,
        }));
    }

    pub(super) fn state_json(&self) -> Value {
        let (
            session_file,
            session_id,
            session_name,
            is_streaming,
            is_compacting,
            steering_mode,
            follow_up_mode,
            thinking_level,
            auto_compaction_enabled,
            auto_retry_enabled,
            pending_message_count,
            model_json,
        ) = {
            let m = self.mutable.lock().unwrap_or_else(|e| e.into_inner());
            let model_info = Self::model_info_from_state(&m);
            (
                m.session_file.clone(),
                m.session_id.clone(),
                m.session_name.clone(),
                matches!(m.active_op, ActiveOp::Streaming { .. }),
                matches!(m.active_op, ActiveOp::Compacting { .. }),
                m.steering_mode.as_str(),
                m.follow_up_mode.as_str(),
                m.thinking_level.clone(),
                m.auto_compaction_enabled,
                m.auto_retry_enabled,
                m.steering_queue.len() + m.follow_up_queue.len(),
                if Self::active_provider_has_auth(&m) {
                    model_info.to_oopbot_json(Some(&m.active_provider))
                } else {
                    Value::Null
                },
            )
        };
        let message_count = self
            .ui_state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .ui_messages
            .len();

        json!({
            "sessionFile": session_file.to_string_lossy(),
            "sessionId": session_id,
            "sessionName": session_name,
            "isStreaming": is_streaming,
            "isCompacting": is_compacting,
            "steeringMode": steering_mode,
            "followUpMode": follow_up_mode,
            "model": model_json,
            "thinkingLevel": thinking_level,
            "autoCompactionEnabled": auto_compaction_enabled,
            "autoRetryEnabled": auto_retry_enabled,
            "messageCount": message_count,
            "pendingMessageCount": pending_message_count,
        })
    }

    pub(super) fn append_session_entry(&self, entry_type: &str, payload: Value) -> String {
        self.ensure_session_header();
        self.ui_state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .append_session_entry_returning_id(entry_type, payload)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn send_line_failure_log_is_rate_limited() {
        // Kegagalan pertama selalu dilog, berapa pun uptime prosesnya (R-L2).
        assert!(send_line_failure_should_log(0, SEND_LINE_FAIL_NEVER_LOGGED));
        assert!(send_line_failure_should_log(
            1_000_000,
            SEND_LINE_FAIL_NEVER_LOGGED
        ));
        // Yang kedua dalam 60 dtk ditekan — anti banjir log.
        assert!(!send_line_failure_should_log(1_000_000 + 59_999, 1_000_000));
        // Sesudah 60 dtk boleh lagi.
        assert!(send_line_failure_should_log(1_000_000 + 60_000, 1_000_000));
    }

    #[test]
    fn send_line_failure_sentinel_wiring_is_locked() {
        // (R-T3) Kunci kabel sentinel: nilai awal tiap bucket adalah
        // "belum pernah dilog". Assert atas konstanta bernama — bukan atas
        // static yang bisa berubah — supaya tes ini deterministik meski tes
        // failing-sink/poison di proses yang sama sudah memanggil report.
        assert_eq!(SEND_LINE_FAIL_INITIAL_LOG_MS, SEND_LINE_FAIL_NEVER_LOGGED);
        // Kabel report: reset satu bucket ke nilai awal, panggil report,
        // pastikan mengembalikan false DAN bucket kini berisi timestamp
        // nyata (bukan sentinel) — artinya predikat + CAS jalan.
        let bucket = send_line_failure_last_log("sink");
        bucket.store(SEND_LINE_FAIL_INITIAL_LOG_MS, Ordering::Relaxed);
        assert!(!report_send_line_failure("sink"));
        assert_ne!(bucket.load(Ordering::Relaxed), SEND_LINE_FAIL_NEVER_LOGGED);
    }

    #[test]
    fn send_line_failure_buckets_are_per_reason() {
        // (R-N3) Tiap alasan punya bucket sendiri.
        assert!(std::ptr::eq(
            send_line_failure_last_log("sink"),
            send_line_failure_last_log("sink")
        ));
        assert!(!std::ptr::eq(
            send_line_failure_last_log("sink"),
            send_line_failure_last_log("stdout")
        ));
        assert!(!std::ptr::eq(
            send_line_failure_last_log("sink"),
            send_line_failure_last_log("sink-poisoned")
        ));
        assert!(!std::ptr::eq(
            send_line_failure_last_log("stdout"),
            send_line_failure_last_log("serialize")
        ));
        // (R-T4) Tiga pasangan yang hilang — melengkapi keenam pasangan
        // untuk 4 alasan, supaya salah petak satu arm langsung ketahuan.
        assert!(!std::ptr::eq(
            send_line_failure_last_log("sink"),
            send_line_failure_last_log("serialize")
        ));
        assert!(!std::ptr::eq(
            send_line_failure_last_log("sink-poisoned"),
            send_line_failure_last_log("serialize")
        ));
        assert!(!std::ptr::eq(
            send_line_failure_last_log("stdout"),
            send_line_failure_last_log("sink-poisoned")
        ));
        // (R-I3) Alasan baru "sink-read-poisoned" masuk bucket OTHER.
        assert!(std::ptr::eq(
            send_line_failure_last_log("sink-read-poisoned"),
            send_line_failure_last_log("serialize")
        ));
    }

    #[test]
    fn send_line_returns_false_when_output_sink_read_is_poisoned() {
        // (R-I3) Racuni OUTPUT_SINK lalu pastikan send_line false, bukan
        // jatuh ke stdout. Pegang output_sink_test_mutex selama racun aktif
        // supaya tidak ada tes lain yang memakai OUTPUT_SINK bersamaan.
        // Guard di bawah membersihkan racun (clear_poison) bahkan bila tes
        // ini gagal di tengah jalan — racun yang tertinggal di static
        // global akan merusak semua tes lain dalam proses yang sama.
        struct ClearPoisonOnDrop;
        impl Drop for ClearPoisonOnDrop {
            fn drop(&mut self) {
                OUTPUT_SINK.clear_poison();
            }
        }
        let _sink_guard = crate::interfaces::rpc::output_sink_test_mutex().blocking_lock();
        let _cleanup = ClearPoisonOnDrop;
        // (R-T5) Prasyarat: lock belum teracuni. Tanpa assert ini, bila lock
        // sudah teracuni sebelumnya tes tetap hijau untuk alasan yang salah.
        assert!(OUTPUT_SINK.read().is_ok());
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _write_guard = OUTPUT_SINK.write().unwrap();
            panic!("poison OUTPUT_SINK for R-I3 test");
        }));
        assert!(OUTPUT_SINK.read().is_err());
        assert!(!RpcRuntime::send_line(&json!({"type": "ping"})));
        OUTPUT_SINK.clear_poison();
        assert!(OUTPUT_SINK.read().is_ok());
        crate::interfaces::rpc::set_output_sink(None);
    }
}
