//! InteractPlugin — Tool komunikasi dua arah bertahap (`notify_user` & `ask_user`).
//!
//! Memungkinkan AI tetap terhubung dengan user saat mengerjakan tugas multi-langkah:
//! - [`NotifyUserTool`] (`notify_user`): mengirim pesan progres (`info` yang me-replace
//!   baris info sebelumnya di UI Android, serta `warning` / `error` sebagai kartu tersendiri)
//!   melalui protokol `extension_ui_request` (`method: "notify"`).
//! - [`AskUserTool`] (`ask_user`): mengajukan pertanyaan interaktif (`confirm`, `select`,
//!   `input`, `editor`) ke UI OOPBoT via `extension_ui_request` dan menunggu jawaban user
//!   lewat `extension_ui_response` tanpa kehilangan state eksekusi.

use super::Plugin;
use crate::tools::{truncate, Tool, ToolRegistry};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Batas default dan maksimum timeout dialog `ask_user` (detik).
pub const DEFAULT_ASK_TIMEOUT_SECS: u64 = 120;
pub const MAX_ASK_TIMEOUT_SECS: u64 = 600;
const MAX_NOTIFY_MESSAGE_BYTES: usize = 2000;
const MAX_ASK_OPTIONS: usize = 20;
// Batas payload `ask_user` (L1): tiap field dipotong dengan `truncate` yang
// sama seperti `notify_user` — satu panggilan model tidak boleh mengirim
// baris JSON raksasa ke UI. `prefill` editor lebih longgar karena isinya
// memang draf teks/kode yang wajar lebih panjang.
const MAX_ASK_MESSAGE_BYTES: usize = 2000;
const MAX_ASK_OPTION_BYTES: usize = 200;
const MAX_ASK_PLACEHOLDER_BYTES: usize = 200;
const MAX_ASK_PREFILL_BYTES: usize = 8000;
/// Batas dialog `ask_user` berturut-turut tanpa jawaban sebelum rem aktif (L5).
const MAX_CONSECUTIVE_UNANSWERED_ASKS: u32 = 3;
/// Jeda pendinginan (detik) setelah rem aktif sebelum dialog baru diizinkan (L5).
const UNANSWERED_ASK_COOLDOWN_SECS: u64 = 300;
/// Batas lunak kunci rem L5 yang disimpan (R2): judul bebas dari model, jadi
/// peta per-(judul, kind) tidak boleh tumbuh tanpa batas. Saat penuh, eviksi
/// membuang entri berhitungan terkecil (R-L1) — kunci yang sedang ter-rem
/// tidak pernah dieviksi. Bila semua kunci sedang ter-rem, kunci baru tetap
/// disisipkan (R-N1): kelebihan di atas cap bersifat sementara dan membatasi
/// diri — entri ter-rem kedaluwarsa sesudah 300 dtk dan `prune_expired`
/// berjalan di tiap akses, jadi peta tidak bisa tumbuh tanpa batas lewat
/// jalur timeout yang digerakkan model (R-N4; jalur cancel lebih cepat
/// hanya lewat respons host).
const MAX_THROTTLE_KEYS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiDialogKind {
    Confirm { message: Option<String> },
    Select { options: Vec<String> },
    Input { placeholder: Option<String> },
    Editor { prefill: Option<String> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiDialogRequest {
    pub title: String,
    pub kind: UiDialogKind,
    pub timeout_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiDialogAnswer {
    Confirmed(bool),
    Value(String),
    Cancelled,
    TimedOut,
}

/// Callback notifikasi ke host. Mengembalikan `true` bila bytes benar-benar
/// tertulis ke channel host (R5) — `false` bila tulis/flush gagal, supaya
/// `emit_notify` bisa membedakan "tidak ada handler" dari "tulis gagal".
pub type NotifyCallback = Arc<dyn Fn(&str, &str) -> bool + Send + Sync>;

/// Hasil pengiriman notifikasi (R5): `bool` mentah tidak cukup — "tidak ada
/// handler" dan "tulis gagal" adalah dua kegagalan yang berbeda.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyOutcome {
    Sent,
    NoHandler,
    WriteFailed,
}
pub type AskCallback = Arc<
    dyn Fn(UiDialogRequest) -> Pin<Box<dyn Future<Output = Result<UiDialogAnswer, String>> + Send>>
        + Send
        + Sync,
>;

#[derive(Default)]
struct InteractState {
    notify_cb: Mutex<Option<NotifyCallback>>,
    ask_cb: Mutex<Option<AskCallback>>,
    /// Hitungan dialog `ask_user` berturut-turut yang berakhir tanpa jawaban
    /// (`timeout` / `cancelled`) + waktu tanpa-jawaban terakhir — rem L5.
    /// Kunci per (judul, kind) (R2): rem satu pertanyaan tidak boleh
    /// memblokir pertanyaan lain yang belum pernah ditanyakan.
    consecutive_unanswered: Mutex<HashMap<(String, &'static str), (u32, Option<Instant>)>>,
}

impl InteractState {
    fn set_notify_handler(&self, cb: NotifyCallback) {
        let mut lock = self.notify_cb.lock().unwrap_or_else(|e| e.into_inner());
        *lock = Some(cb);
    }

    fn set_ask_handler(&self, cb: AskCallback) {
        let mut lock = self.ask_cb.lock().unwrap_or_else(|e| e.into_inner());
        *lock = Some(cb);
    }

    fn emit_notify(&self, level: &str, message: &str) -> NotifyOutcome {
        let cb = self
            .notify_cb
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        match cb {
            Some(f) => {
                if f(level, message) {
                    NotifyOutcome::Sent
                } else {
                    NotifyOutcome::WriteFailed
                }
            }
            None => NotifyOutcome::NoHandler,
        }
    }

    fn ask_handler(&self) -> Option<AskCallback> {
        self.ask_cb
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Buang entri rem yang sudah lewat masa pendinginan; dipanggil di setiap
    /// akses agar peta tidak menahan kunci usang selamanya (R2).
    fn prune_expired(map: &mut HashMap<(String, &'static str), (u32, Option<Instant>)>) {
        let cooldown = Duration::from_secs(UNANSWERED_ASK_COOLDOWN_SECS);
        map.retain(|_, (_, last)| last.map(|at| at.elapsed() < cooldown).unwrap_or(false));
    }

    /// Sisa detik pendinginan bila rem pengulangan aktif untuk kunci ini
    /// (`None` bila tidak). Rem aktif setelah
    /// `MAX_CONSECUTIVE_UNANSWERED_ASKS` dialog berturut-turut dengan judul
    /// dan kind yang sama tanpa jawaban; hitungan kedaluwarsa sendiri setelah
    /// masa pendinginan.
    fn ask_throttle_remaining_secs(&self, key: &(String, &'static str)) -> Option<u64> {
        let mut map = self
            .consecutive_unanswered
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        Self::prune_expired(&mut map);
        let (count, last) = map.get(key)?;
        if *count < MAX_CONSECUTIVE_UNANSWERED_ASKS {
            return None;
        }
        let elapsed = last.map(|at| at.elapsed()).unwrap_or(Duration::MAX);
        let cooldown = Duration::from_secs(UNANSWERED_ASK_COOLDOWN_SECS);
        if elapsed >= cooldown {
            return None;
        }
        Some(cooldown.saturating_sub(elapsed).as_secs().max(1))
    }

    /// Catat hasil satu dialog untuk kunci ini: jawaban menghapus kunci,
    /// `timeout` / `cancelled` menaikkan. Kunci baru yang masuk saat peta
    /// penuh membuang entri berhitungan terkecil (R-L1); bila semua kunci
    /// sedang ter-rem, kunci baru tetap disisipkan (R-N1) — cap 64 adalah
    /// batas lunak untuk kunci yang belum ter-rem.
    fn record_ask_outcome(&self, key: &(String, &'static str), answered: bool) {
        let mut map = self
            .consecutive_unanswered
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        Self::prune_expired(&mut map);
        if answered {
            map.remove(key);
            return;
        }
        if !map.contains_key(key) && map.len() >= MAX_THROTTLE_KEYS {
            // Eviksi (R-L1): buang entri dengan hitungan terkecil (ties: yang
            // terlama) — JANGAN PERNAH membuang kunci yang sedang ter-rem
            // (count >= MAX): itu melepas rem aktif sebelum cooldown habis.
            // Bila semua kunci sedang ter-rem, kunci baru TETAP disisipkan
            // (R-N1): cap 64 adalah batas lunak. Kelebihan di atas cap
            // bersifat sementara — tiap entri ter-rem kedaluwarsa sesudah
            // 300 dtk dan prune berjalan di tiap akses — dan jauh lebih murah
            // daripada membiarkan kunci baru mengulang tanpa rem.
            if let Some((oldest, count)) = map
                .iter()
                .min_by_key(|(_, (count, last))| (*count, *last))
                .map(|(k, (count, _))| (k.clone(), *count))
            {
                if count < MAX_CONSECUTIVE_UNANSWERED_ASKS {
                    map.remove(&oldest);
                }
            }
        }
        let entry = map.entry(key.clone()).or_insert((0, None));
        entry.0 = entry.0.saturating_add(1);
        entry.1 = Some(Instant::now());
    }
}

pub struct InteractPlugin {
    state: Arc<InteractState>,
}

impl Default for InteractPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl InteractPlugin {
    pub fn new() -> Self {
        Self {
            state: Arc::new(InteractState::default()),
        }
    }

    /// Daftarkan callback pengiriman notifikasi UI (mis. `extension_ui_request` `method: "notify"`).
    pub fn set_notify_handler(&self, cb: NotifyCallback) {
        self.state.set_notify_handler(cb);
    }

    /// Daftarkan callback dialog interaktif UI (`confirm`, `select`, `input`, `editor`).
    pub fn set_ask_handler(&self, cb: AskCallback) {
        self.state.set_ask_handler(cb);
    }
}

#[async_trait]
impl Plugin for InteractPlugin {
    fn id(&self) -> &str {
        "oopbot-interact"
    }

    fn aliases(&self) -> Vec<&'static str> {
        vec!["interact", "ui"]
    }

    fn name(&self) -> &str {
        "OOPBoT Interactive Chat"
    }

    fn description(&self) -> &str {
        "Mengirim pembaruan progres bertahap (`notify_user`) dan mengajukan dialog interaktif (`ask_user`) di tengah tugas"
    }

    fn register_tools(&self, registry: &mut ToolRegistry) {
        registry.register(Box::new(NotifyUserTool {
            state: Arc::clone(&self.state),
        }));
        registry.register(Box::new(AskUserTool {
            state: Arc::clone(&self.state),
        }));
    }

    fn system_prompt_append(&self) -> Option<String> {
        Some(
            "## Interactive Progress & User Clarification Guidelines\n\
            - Use `notify_user` to send incremental progress updates to the chat UI during long multi-step tasks (`level: \"info\"`, or `\"warning\"`/`\"error\"` for important alerts).\n\
            - Use `ask_user` when you need a decision, confirmation (`confirm`), option selection (`select`), or text input (`input`/`editor`) from the user mid-workflow without abandoning task context."
                .to_string(),
        )
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

fn optional_str<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    if args[key].is_null() {
        return Ok(None);
    }
    args[key]
        .as_str()
        .map(Some)
        .ok_or_else(|| format!("argumen '{}' harus berupa string", key))
}

/// Potong `s` ke `max` byte dan laporkan apakah pemotongan terjadi (R-N6).
fn truncate_flagged(s: &str, max: usize) -> (String, bool) {
    (truncate(s, max), s.len() > max)
}

/// Parse + validasi `options` untuk `ask_user` (dipakai `preview` dan `execute`).
/// Mengembalikan juga apakah ada item yang terpotong (R-N6) — dipakai `execute`
/// untuk menggemakan pemotongan di hasil.
fn parse_ask_options(args: &Value) -> Result<(Option<Vec<String>>, bool), String> {
    if args["options"].is_null() {
        return Ok((None, false));
    }
    let arr = args["options"]
        .as_array()
        .ok_or_else(|| "argumen 'options' harus berupa array string".to_string())?;
    if arr.len() > MAX_ASK_OPTIONS {
        return Err(format!(
            "Jumlah 'options' maksimal {} item",
            MAX_ASK_OPTIONS
        ));
    }
    let mut list = Vec::with_capacity(arr.len());
    let mut truncated = false;
    for (idx, item) in arr.iter().enumerate() {
        let s = item
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                format!("Elemen 'options[{}]' harus berupa string non-kosong", idx)
            })?;
        // (L1) Tiap item dipotong ke MAX_ASK_OPTION_BYTES — label pilihan
        // yang panjangnya 100 KB tidak boleh lolos ke UI.
        let (item, was_truncated) = truncate_flagged(s, MAX_ASK_OPTION_BYTES);
        truncated |= was_truncated;
        list.push(item);
    }
    Ok((Some(list), truncated))
}

/// Tentukan kind dialog dari argumen — SATU jalur untuk `preview` dan `execute`
/// (N1). `kind` eksplisit yang valid menang; tanpa `kind`, `options` yang ada
/// berarti `select`, selainnya `input`. `select` tanpa `options` (atau dengan
/// `options` kosong) ditolak di sini, bukan di ujung `execute`.
fn resolve_ask_kind(args: &Value, options: &Option<Vec<String>>) -> Result<&'static str, String> {
    let explicit_kind = optional_str(args, "kind")?.map(|s| s.trim().to_ascii_lowercase());
    match explicit_kind.as_deref() {
        Some("confirm") => Ok("confirm"),
        Some("input") => Ok("input"),
        Some("editor") => Ok("editor"),
        Some("select") => match options {
            Some(opts) if !opts.is_empty() => Ok("select"),
            Some(_) => Err("argumen 'options' minimal berisi 1 pilihan".to_string()),
            None => Err("argumen 'options' wajib diisi untuk dialog kind 'select'".to_string()),
        },
        Some(other) => Err(format!(
            "Nilai 'kind' tidak valid: '{}' (gunakan 'confirm', 'select', 'input', atau 'editor')",
            other
        )),
        None => match options {
            Some(opts) if !opts.is_empty() => Ok("select"),
            Some(_) => Err("argumen 'options' minimal berisi 1 pilihan".to_string()),
            None => Ok("input"),
        },
    }
}

/// Tolak argumen yang diberikan untuk kind dialog lain (L3). Sebelumnya
/// argumen semacam itu divalidasi lalu dibuang diam-diam; kini model mendapat
/// pesan jelas bahwa argumennya tidak dipakai.
///
/// Aturan "diberikan" (R1): satu aturan yang sama untuk keempat argumen —
/// array kosong / string kosong-atau-whitespace dianggap TIDAK diberikan,
/// jadi tidak memicu penolakan.
fn reject_mismatched_kind_args(
    args: &Value,
    kind_name: &str,
    options: &Option<Vec<String>>,
) -> Result<(), String> {
    if options.as_ref().is_some_and(|v| !v.is_empty()) && kind_name != "select" {
        return Err(format!(
            "argumen 'options' hanya berlaku untuk dialog kind 'select' (kind saat ini '{}')",
            kind_name
        ));
    }
    if optional_str(args, "message")?
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some()
        && kind_name != "confirm"
    {
        return Err(format!(
            "argumen 'message' hanya berlaku untuk dialog kind 'confirm' (kind saat ini '{}')",
            kind_name
        ));
    }
    if optional_str(args, "placeholder")?
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some()
        && kind_name != "input"
    {
        return Err(format!(
            "argumen 'placeholder' hanya berlaku untuk dialog kind 'input' (kind saat ini '{}')",
            kind_name
        ));
    }
    if optional_str(args, "prefill")?
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some()
        && kind_name != "editor"
    {
        return Err(format!(
            "argumen 'prefill' hanya berlaku untuk dialog kind 'editor' (kind saat ini '{}')",
            kind_name
        ));
    }
    Ok(())
}

pub struct NotifyUserTool {
    state: Arc<InteractState>,
}

#[async_trait]
impl Tool for NotifyUserTool {
    fn name(&self) -> &'static str {
        "notify_user"
    }

    fn description(&self) -> &'static str {
        "Send a brief incremental progress update or notice to the user's chat UI while a task is running."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "message": {
                    "type": "string",
                    "description": "Progress update or notification text to display to the user."
                },
                "level": {
                    "type": "string",
                    "enum": ["info", "warning", "error"],
                    "description": "Notification severity (default \"info\"). Consecutive \"info\" notices update the progress status in place."
                }
            },
            "required": ["message"]
        })
    }

    fn preview(&self, args: &Value) -> String {
        let level = args["level"].as_str().unwrap_or("info");
        let msg = truncate(args["message"].as_str().unwrap_or(""), 60);
        format!("notify_user [{}]: {}", level, msg)
    }

    async fn execute(&self, args: &Value) -> Result<Value, String> {
        let raw_msg = args["message"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "argumen 'message' (string) wajib diisi untuk notify_user".to_string())?;

        let level = match optional_str(args, "level")? {
            None => "info",
            Some(l) => match l.trim().to_ascii_lowercase().as_str() {
                "info" => "info",
                "warning" => "warning",
                "error" => "error",
                other => {
                    return Err(format!(
                        "Nilai 'level' tidak valid: '{}' (gunakan 'info', 'warning', atau 'error')",
                        other
                    ))
                }
            },
        };

        let message = truncate(raw_msg, MAX_NOTIFY_MESSAGE_BYTES);
        // `emit_notify` kini mengembalikan hasil tulis lewat kontrak callback
        // (R5), jadi `status` jujur di tiga kasus: terkirim, tidak ada
        // handler (R3), dan tulis gagal — bukan lagi "sent" untuk semuanya.
        let (status, handler_registered) = match self.state.emit_notify(level, &message) {
            NotifyOutcome::Sent => ("sent", true),
            NotifyOutcome::NoHandler => ("no_handler", false),
            NotifyOutcome::WriteFailed => ("write_failed", true),
        };

        Ok(json!({
            "status": status,
            "handler_registered": handler_registered,
            "level": level,
            "message": message
        }))
    }
}

pub struct AskUserTool {
    state: Arc<InteractState>,
}

#[async_trait]
impl Tool for AskUserTool {
    fn name(&self) -> &'static str {
        "ask_user"
    }

    fn description(&self) -> &'static str {
        "Prompt the user with an interactive UI dialog (`confirm`, `select`, `input`, or `editor`) and wait for their response."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "title": {
                    "type": "string",
                    "description": "Short question or dialog title displayed to the user."
                },
                "kind": {
                    "type": "string",
                    "enum": ["confirm", "select", "input", "editor"],
                    "description": "Dialog type (defaults to \"select\" when `options` is provided, otherwise \"input\")."
                },
                "message": {
                    "type": "string",
                    "description": "Additional body text for `confirm` dialogs (truncated to 2000 bytes)."
                },
                "options": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Choices for a `select` dialog (max 20 options, each truncated to 200 bytes)."
                },
                "placeholder": {
                    "type": "string",
                    "description": "Placeholder text for an `input` dialog (truncated to 200 bytes)."
                },
                "prefill": {
                    "type": "string",
                    "description": "Initial text for an `editor` dialog (truncated to 8000 bytes)."
                },
                "timeout_secs": {
                    "type": "integer",
                    "description": "How long to wait for the user's response in seconds (default 120, max 600). The effective value is echoed in the result as `timeout_secs`."
                }
            },
            "required": ["title"]
        })
    }

    fn preview(&self, args: &Value) -> String {
        let title = truncate(args["title"].as_str().unwrap_or(""), 60);
        // Jalur validasi kind yang sama dengan `execute` (N1): preview tidak
        // boleh menjanjikan dialog yang `execute` akan tolak.
        let resolved = parse_ask_options(args).and_then(|(options, _)| {
            resolve_ask_kind(args, &options)
                .and_then(|kind| reject_mismatched_kind_args(args, kind, &options).map(|_| kind))
        });
        match resolved {
            Ok(kind) => format!("ask_user ({}): {}", kind, title),
            Err(err) => format!("ask_user (invalid: {})", err),
        }
    }

    async fn execute(&self, args: &Value) -> Result<Value, String> {
        let title = args["title"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "argumen 'title' (string) wajib diisi untuk ask_user".to_string())?
            .chars()
            .take(240)
            .collect::<String>();

        let (options, options_truncated) = parse_ask_options(args)?;
        let kind_name = resolve_ask_kind(args, &options)?;
        reject_mismatched_kind_args(args, kind_name, &options)?;

        let timeout_secs = if args["timeout_secs"].is_null() {
            DEFAULT_ASK_TIMEOUT_SECS
        } else {
            let secs = args["timeout_secs"]
                .as_u64()
                .ok_or_else(|| "argumen 'timeout_secs' harus berupa bilangan bulat non-negatif".to_string())?;
            if secs == 0 {
                return Err("argumen 'timeout_secs' minimal 1 detik".to_string());
            }
            secs.min(MAX_ASK_TIMEOUT_SECS)
        };

        // `truncated` menggemakan pemotongan ke hasil (R-N6) supaya model
        // tahu bila sebagian payload tidak tampil di UI.
        let (kind, truncated) = match kind_name {
            "confirm" => {
                let raw = optional_str(args, "message")?
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let truncated = raw.is_some_and(|s| s.len() > MAX_ASK_MESSAGE_BYTES);
                let message = raw.map(|s| truncate(s, MAX_ASK_MESSAGE_BYTES));
                (UiDialogKind::Confirm { message }, truncated)
            }
            "select" => {
                let opts = options.ok_or_else(|| {
                    "argumen 'options' wajib diisi untuk dialog kind 'select'".to_string()
                })?;
                if opts.is_empty() {
                    return Err("argumen 'options' minimal berisi 1 pilihan".to_string());
                }
                (UiDialogKind::Select { options: opts }, options_truncated)
            }
            "input" => {
                let raw = optional_str(args, "placeholder")?
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let truncated = raw.is_some_and(|s| s.len() > MAX_ASK_PLACEHOLDER_BYTES);
                let placeholder = raw.map(|s| truncate(s, MAX_ASK_PLACEHOLDER_BYTES));
                (UiDialogKind::Input { placeholder }, truncated)
            }
            "editor" => {
                let raw = optional_str(args, "prefill")?;
                let truncated = raw.is_some_and(|s| s.len() > MAX_ASK_PREFILL_BYTES);
                let prefill = raw.map(|s| truncate(s, MAX_ASK_PREFILL_BYTES));
                (UiDialogKind::Editor { prefill }, truncated)
            }
            _ => unreachable!(),
        };

        let handler = self.state.ask_handler().ok_or_else(|| {
            "Dialog interaktif UI ('ask_user') tidak tersedia pada mode runtime ini".to_string()
        })?;

        // Rem pengulangan (L5): dialog yang sama diulang tanpa jawaban.
        // Kunci per (judul, kind) (R2) — rem satu pertanyaan tidak memblokir
        // pertanyaan lain.
        let throttle_key = (title.clone(), kind_name);
        if let Some(remaining) = self.state.ask_throttle_remaining_secs(&throttle_key) {
            return Err(format!(
                "Dialog 'ask_user' ('{}', kind '{}') ditolak sementara: {} dialog berturut-turut berakhir tanpa jawaban (timeout/dibatalkan); coba lagi dalam sekitar {} detik",
                throttle_key.0, throttle_key.1, MAX_CONSECUTIVE_UNANSWERED_ASKS, remaining
            ));
        }

        let answer = handler(UiDialogRequest {
            title,
            kind,
            timeout_secs,
        })
        .await?;
        self.state.record_ask_outcome(
            &throttle_key,
            !matches!(answer, UiDialogAnswer::TimedOut | UiDialogAnswer::Cancelled),
        );

        Ok(match answer {
            UiDialogAnswer::Confirmed(confirmed) => json!({
                "status": "answered",
                "kind": kind_name,
                "timeout_secs": timeout_secs,
                "truncated": truncated,
                "confirmed": confirmed
            }),
            UiDialogAnswer::Value(value) => json!({
                "status": "answered",
                "kind": kind_name,
                "timeout_secs": timeout_secs,
                "truncated": truncated,
                "value": value
            }),
            UiDialogAnswer::Cancelled => json!({
                "status": "cancelled",
                "kind": kind_name,
                "timeout_secs": timeout_secs,
                "truncated": truncated,
                "cancelled": true
            }),
            UiDialogAnswer::TimedOut => json!({
                "status": "timeout",
                "kind": kind_name,
                "timeout_secs": timeout_secs,
                "truncated": truncated,
                "timed_out": true
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;
    use std::time::{Duration, Instant};

    fn setup_interact() -> (InteractPlugin, ToolRegistry) {
        let plugin = InteractPlugin::new();
        let mut reg = ToolRegistry::new();
        plugin.register_tools(&mut reg);
        (plugin, reg)
    }

    #[tokio::test]
    async fn notify_user_validates_inputs_and_invokes_callback() {
        let (plugin, reg) = setup_interact();
        let tool = reg.get("notify_user").unwrap();

        let captured = Arc::new(StdMutex::new(Vec::<(String, String)>::new()));
        let cap_clone = Arc::clone(&captured);
        plugin.set_notify_handler(Arc::new(move |lvl, msg| {
            cap_clone
                .lock()
                .unwrap()
                .push((lvl.to_string(), msg.to_string()));
            true
        }));

        assert!(tool.execute(&json!({})).await.is_err());
        assert!(tool
            .execute(&json!({ "message": "   " }))
            .await
            .is_err());
        assert!(tool
            .execute(&json!({ "message": "ok", "level": "fatal" }))
            .await
            .is_err());
        assert!(tool
            .execute(&json!({ "message": "ok", "level": 123 }))
            .await
            .is_err());

        let res = tool
            .execute(&json!({ "message": "Kompilasi selesai 50%", "level": "warning" }))
            .await
            .unwrap();
        assert_eq!(res["status"], "sent");
        assert_eq!(res["handler_registered"], true);
        assert_eq!(res["level"], "warning");
        assert_eq!(
            captured.lock().unwrap().as_slice(),
            &[("warning".to_string(), "Kompilasi selesai 50%".to_string())]
        );
    }

    #[tokio::test]
    async fn ask_user_validates_inputs_and_maps_dialog_answers() {
        let (plugin, reg) = setup_interact();
        let tool = reg.get("ask_user").unwrap();

        // Tanpa handler -> error jelas
        assert!(tool.execute(&json!({ "title": "Pilih branch?" })).await.is_err());

        let last_req = Arc::new(StdMutex::new(None::<UiDialogRequest>));
        let req_clone = Arc::clone(&last_req);
        plugin.set_ask_handler(Arc::new(move |req| {
            *req_clone.lock().unwrap() = Some(req.clone());
            Box::pin(async move {
                match req.kind {
                    UiDialogKind::Confirm { .. } => Ok(UiDialogAnswer::Confirmed(true)),
                    UiDialogKind::Select { options } => {
                        Ok(UiDialogAnswer::Value(options[1].clone()))
                    }
                    UiDialogKind::Input { .. } => Ok(UiDialogAnswer::Value("custom-val".into())),
                    UiDialogKind::Editor { .. } => Ok(UiDialogAnswer::Cancelled),
                }
            })
        }));

        // Validasi argumen salah
        assert!(tool.execute(&json!({})).await.is_err());
        assert!(tool
            .execute(&json!({ "title": "Pilih", "kind": "select" }))
            .await
            .is_err());
        assert!(tool
            .execute(&json!({ "title": "Pilih", "options": [] }))
            .await
            .is_err());
        assert!(tool
            .execute(&json!({ "title": "Pilih", "timeout_secs": 0 }))
            .await
            .is_err());
        assert!(tool
            .execute(&json!({ "title": "Pilih", "timeout_secs": -5 }))
            .await
            .is_err());

        // Auto-infer kind = select saat options ada
        let sel = tool
            .execute(&json!({
                "title": "Target deploy?",
                "options": ["staging", "production"]
            }))
            .await
            .unwrap();
        assert_eq!(sel["status"], "answered");
        assert_eq!(sel["kind"], "select");
        assert_eq!(sel["value"], "production");

        let conf = tool
            .execute(&json!({
                "title": "Lanjut migrasi DB?",
                "kind": "confirm",
                "message": "Schema akan diperbarui"
            }))
            .await
            .unwrap();
        assert_eq!(conf["confirmed"], true);

        let inp = tool
            .execute(&json!({ "title": "Nama service?", "placeholder": "oopbot-api" }))
            .await
            .unwrap();
        assert_eq!(inp["kind"], "input");
        assert_eq!(inp["value"], "custom-val");

        let ed = tool
            .execute(&json!({ "title": "Edit pesan commit", "kind": "editor", "prefill": "feat: " }))
            .await
            .unwrap();
        assert_eq!(ed["status"], "cancelled");
        assert_eq!(ed["cancelled"], true);
    }

    #[tokio::test]
    async fn notify_user_status_reflects_write_result() {
        let (plugin, reg) = setup_interact();
        let tool = reg.get("notify_user").unwrap();

        // Tanpa handler: status jujur "no_handler", bukan "sent" (R3).
        let res = tool.execute(&json!({ "message": "halo" })).await.unwrap();
        assert_eq!(res["status"], "no_handler");
        assert_eq!(res["handler_registered"], false);
        assert!(res.get("delivered").is_none());

        // Handler yang tulisnya berhasil: "sent".
        plugin.set_notify_handler(Arc::new(|_, _| true));
        let res = tool.execute(&json!({ "message": "halo" })).await.unwrap();
        assert_eq!(res["status"], "sent");
        assert_eq!(res["handler_registered"], true);
        assert!(res.get("delivered").is_none());

        // Handler yang tulisnya gagal: "write_failed", handler tetap terdaftar (R5).
        plugin.set_notify_handler(Arc::new(|_, _| false));
        let res = tool.execute(&json!({ "message": "halo" })).await.unwrap();
        assert_eq!(res["status"], "write_failed");
        assert_eq!(res["handler_registered"], true);
        assert!(res.get("delivered").is_none());
    }

    #[tokio::test]
    async fn ask_user_rejects_args_for_other_kinds() {
        let (plugin, reg) = setup_interact();
        let tool = reg.get("ask_user").unwrap();
        plugin.set_ask_handler(Arc::new(move |req| {
            Box::pin(async move {
                match req.kind {
                    UiDialogKind::Confirm { .. } => Ok(UiDialogAnswer::Confirmed(true)),
                    UiDialogKind::Select { .. } => Ok(UiDialogAnswer::Value("v".into())),
                    UiDialogKind::Input { .. } => Ok(UiDialogAnswer::Value("v".into())),
                    UiDialogKind::Editor { .. } => Ok(UiDialogAnswer::Cancelled),
                }
            })
        }));

        // Argumen milik kind lain kini ditolak dengan pesan jelas, bukan dibuang.
        for args in [
            json!({ "title": "T?", "kind": "confirm", "options": ["a"] }),
            json!({ "title": "T?", "kind": "confirm", "placeholder": "x" }),
            json!({ "title": "T?", "kind": "confirm", "prefill": "x" }),
            json!({ "title": "T?", "kind": "select", "options": ["a"], "message": "m" }),
            json!({ "title": "T?", "kind": "select", "options": ["a"], "placeholder": "x" }),
            json!({ "title": "T?", "kind": "input", "options": ["a"] }),
            json!({ "title": "T?", "kind": "input", "prefill": "x" }),
            json!({ "title": "T?", "kind": "editor", "options": ["a"] }),
            json!({ "title": "T?", "kind": "editor", "message": "m" }),
        ] {
            let err = tool.execute(&args).await.unwrap_err();
            assert!(err.contains("hanya berlaku untuk"), "{}", err);
        }

        // Argumen null / string kosong tetap dianggap tidak diberikan.
        assert!(tool
            .execute(&json!({ "title": "T?", "kind": "confirm", "options": null }))
            .await
            .is_ok());
        assert!(tool
            .execute(&json!({ "title": "T?", "kind": "input", "message": "   " }))
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn ask_user_ignores_empty_args_for_other_kinds() {
        // R1: satu aturan "diberikan" untuk keempat argumen — array kosong /
        // string kosong-atau-whitespace dianggap tidak diberikan (R4: dikunci tes).
        let (plugin, reg) = setup_interact();
        let tool = reg.get("ask_user").unwrap();
        plugin.set_ask_handler(Arc::new(move |req| {
            Box::pin(async move {
                match req.kind {
                    UiDialogKind::Confirm { .. } => Ok(UiDialogAnswer::Confirmed(true)),
                    UiDialogKind::Select { .. } => Ok(UiDialogAnswer::Value("v".into())),
                    UiDialogKind::Input { .. } => Ok(UiDialogAnswer::Value("v".into())),
                    UiDialogKind::Editor { .. } => Ok(UiDialogAnswer::Cancelled),
                }
            })
        }));

        // Nilai kosong untuk kind lain: lolos, bukan error.
        for args in [
            json!({ "title": "T?", "kind": "confirm", "options": [] }),
            json!({ "title": "T?", "kind": "input", "prefill": "" }),
            json!({ "title": "T?", "kind": "input", "prefill": "   " }),
            json!({ "title": "T?", "kind": "editor", "placeholder": "" }),
            json!({ "title": "T?", "kind": "select", "options": ["a"], "message": "" }),
        ] {
            assert!(tool.execute(&args).await.is_ok(), "{:?}", args);
        }

        // Nilai tak-kosong untuk kind lain tetap ditolak.
        assert!(tool
            .execute(&json!({ "title": "T?", "kind": "input", "prefill": "x" }))
            .await
            .is_err());
        assert!(tool
            .execute(&json!({ "title": "T?", "kind": "confirm", "options": ["a"] }))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn ask_user_echoes_effective_timeout() {
        let (plugin, reg) = setup_interact();
        let tool = reg.get("ask_user").unwrap();
        plugin.set_ask_handler(Arc::new(move |req| {
            Box::pin(async move {
                assert!(req.timeout_secs <= MAX_ASK_TIMEOUT_SECS);
                Ok(UiDialogAnswer::Value("v".into()))
            })
        }));

        // Clamp 3600 -> 600 digemakan di hasil, bukan diam-diam.
        let res = tool
            .execute(&json!({
                "title": "T?",
                "options": ["a", "b"],
                "timeout_secs": 3600
            }))
            .await
            .unwrap();
        assert_eq!(res["timeout_secs"], 600);

        // Default 120 ikut digemakan.
        let res = tool
            .execute(&json!({ "title": "T?", "options": ["a", "b"] }))
            .await
            .unwrap();
        assert_eq!(res["timeout_secs"], 120);

        // Nilai dalam batas digemakan apa adanya.
        let res = tool
            .execute(&json!({ "title": "T?", "options": ["a", "b"], "timeout_secs": 30 }))
            .await
            .unwrap();
        assert_eq!(res["timeout_secs"], 30);
    }

    #[tokio::test]
    async fn ask_user_throttles_after_repeated_unanswered_dialogs() {
        let (plugin, reg) = setup_interact();
        let tool = reg.get("ask_user").unwrap();

        // 0 = timeout, 1 = dijawab, 2 = dibatalkan.
        let mode = Arc::new(StdMutex::new(0u8));
        let mode_clone = Arc::clone(&mode);
        plugin.set_ask_handler(Arc::new(move |_| {
            let m = *mode_clone.lock().unwrap();
            Box::pin(async move {
                match m {
                    1 => Ok(UiDialogAnswer::Value("ok".into())),
                    2 => Ok(UiDialogAnswer::Cancelled),
                    _ => Ok(UiDialogAnswer::TimedOut),
                }
            })
        }));

        // Tiga timeout berturut-turut masih diizinkan ...
        for _ in 0..3 {
            let res = tool
                .execute(&json!({ "title": "T?", "options": ["a"] }))
                .await
                .unwrap();
            assert_eq!(res["status"], "timeout");
        }
        // ... yang keempat ditolak tanpa membuka dialog baru.
        let err = tool
            .execute(&json!({ "title": "T?", "options": ["a"] }))
            .await
            .unwrap_err();
        assert!(err.contains("ditolak sementara"), "{}", err);

        // Setelah masa pendinginan lewat, rem lepas sendiri.
        {
            let mut map = plugin
                .state
                .consecutive_unanswered
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some((_, last)) = map.get_mut(&("T?".to_string(), "select")) {
                *last =
                    Some(Instant::now() - Duration::from_secs(UNANSWERED_ASK_COOLDOWN_SECS + 1));
            }
        }
        // Satu jawaban me-reset hitungan; timeout + batal ikut dihitung.
        *mode.lock().unwrap() = 1;
        let res = tool
            .execute(&json!({ "title": "T?", "options": ["a"] }))
            .await
            .unwrap();
        assert_eq!(res["status"], "answered");
        *mode.lock().unwrap() = 0;
        let res = tool
            .execute(&json!({ "title": "T?", "options": ["a"] }))
            .await
            .unwrap();
        assert_eq!(res["status"], "timeout");
        *mode.lock().unwrap() = 2;
        let res = tool
            .execute(&json!({ "title": "T?", "options": ["a"] }))
            .await
            .unwrap();
        assert_eq!(res["status"], "cancelled");
        *mode.lock().unwrap() = 0;
        let res = tool
            .execute(&json!({ "title": "T?", "options": ["a"] }))
            .await
            .unwrap();
        assert_eq!(res["status"], "timeout");
        let err = tool
            .execute(&json!({ "title": "T?", "options": ["a"] }))
            .await
            .unwrap_err();
        assert!(err.contains("ditolak sementara"), "{}", err);
    }

    #[tokio::test]
    async fn ask_user_throttle_is_per_title_and_kind() {
        let (plugin, reg) = setup_interact();
        let tool = reg.get("ask_user").unwrap();

        // Semua dialog berakhir timeout.
        plugin.set_ask_handler(Arc::new(move |_| {
            Box::pin(async move { Ok(UiDialogAnswer::TimedOut) })
        }));

        // Tiga timeout pada ("T1", select) mengaktifkan rem untuk kunci itu.
        for _ in 0..3 {
            let res = tool
                .execute(&json!({ "title": "T1", "options": ["a"] }))
                .await
                .unwrap();
            assert_eq!(res["status"], "timeout");
        }
        let err = tool
            .execute(&json!({ "title": "T1", "options": ["a"] }))
            .await
            .unwrap_err();
        assert!(err.contains("ditolak sementara"), "{}", err);

        // Judul lain dengan kind yang sama tidak ikut terblokir (R2).
        let res = tool
            .execute(&json!({ "title": "T2", "options": ["a"] }))
            .await
            .unwrap();
        assert_eq!(res["status"], "timeout");

        // Judul yang sama dengan kind lain juga tidak ikut terblokir (R2).
        let res = tool
            .execute(&json!({ "title": "T1", "kind": "confirm", "message": "yakin?" }))
            .await
            .unwrap();
        assert_eq!(res["status"], "timeout");

        // Kunci yang terblokir tetap terblokir — yang lain tidak me-reset-nya.
        let err = tool
            .execute(&json!({ "title": "T1", "options": ["a"] }))
            .await
            .unwrap_err();
        assert!(err.contains("ditolak sementara"), "{}", err);
    }

    #[tokio::test]
    async fn ask_user_throttle_reset_and_eviction_are_per_key() {
        let (plugin, reg) = setup_interact();
        let tool = reg.get("ask_user").unwrap();

        // 0 = timeout, 1 = dijawab.
        let mode = Arc::new(StdMutex::new(0u8));
        let mode_clone = Arc::clone(&mode);
        plugin.set_ask_handler(Arc::new(move |_| {
            let m = *mode_clone.lock().unwrap();
            Box::pin(async move {
                match m {
                    1 => Ok(UiDialogAnswer::Value("ok".into())),
                    _ => Ok(UiDialogAnswer::TimedOut),
                }
            })
        }));

        // (1) Jawaban pada kunci lain tidak me-reset kunci ini (R-T1).
        for _ in 0..2 {
            let res = tool
                .execute(&json!({ "title": "T1", "options": ["a"] }))
                .await
                .unwrap();
            assert_eq!(res["status"], "timeout");
        }
        *mode.lock().unwrap() = 1;
        let res = tool
            .execute(&json!({ "title": "T2", "options": ["a"] }))
            .await
            .unwrap();
        assert_eq!(res["status"], "answered");
        *mode.lock().unwrap() = 0;
        let res = tool
            .execute(&json!({ "title": "T1", "options": ["a"] }))
            .await
            .unwrap();
        assert_eq!(res["status"], "timeout");
        // Hitungan T1 tetap 3 (2 + 1), bukan 1 — dialog keempat ditolak.
        let err = tool
            .execute(&json!({ "title": "T1", "options": ["a"] }))
            .await
            .unwrap_err();
        assert!(err.contains("ditolak sementara"), "{}", err);

        // (2) Eviksi tidak membuang kunci yang sedang ter-rem (R-L1/R-T1).
        // Isi peta langsung: 63 kunci count=1 + 1 kunci ter-rem (count=3).
        {
            let mut map = plugin
                .state
                .consecutive_unanswered
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            map.clear();
            let now = Instant::now();
            for i in 0..63 {
                map.insert((format!("K{:02}", i), "select"), (1, Some(now)));
            }
            map.insert(("BRAKED".to_string(), "select"), (3, Some(now)));
        }
        // Catat timeout untuk kunci baru saat peta penuh (64 kunci).
        plugin
            .state
            .record_ask_outcome(&("NEW".to_string(), "select"), false);
        {
            let map = plugin
                .state
                .consecutive_unanswered
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            assert_eq!(map.len(), MAX_THROTTLE_KEYS);
            // Kunci ter-rem dipertahankan (R-L1) ...
            assert_eq!(
                map.get(&("BRAKED".to_string(), "select")).map(|(c, _)| *c),
                Some(3)
            );
            // ... dan kunci baru tercatat (satu kunci count=1 dieviksi).
            assert_eq!(
                map.get(&("NEW".to_string(), "select")).map(|(c, _)| *c),
                Some(1)
            );
            assert_eq!(map.values().filter(|(c, _)| *c == 1).count(), 63);
        }
        // Kunci ter-rem tetap memblokir.
        assert!(plugin
            .state
            .ask_throttle_remaining_secs(&("BRAKED".to_string(), "select"))
            .is_some());

        // (3) Bila semua kunci sedang ter-rem, kunci baru TETAP disisipkan
        // (R-N1) — cap adalah batas lunak; tidak ada rem yang dilepas dan
        // tidak ada catatan yang hilang.
        {
            let mut map = plugin
                .state
                .consecutive_unanswered
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for (_, (count, _)) in map.iter_mut() {
                *count = MAX_CONSECUTIVE_UNANSWERED_ASKS;
            }
        }
        plugin
            .state
            .record_ask_outcome(&("NEW2".to_string(), "select"), false);
        {
            let map = plugin
                .state
                .consecutive_unanswered
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            assert_eq!(map.len(), MAX_THROTTLE_KEYS + 1);
            assert_eq!(
                map.get(&("NEW2".to_string(), "select")).map(|(c, _)| *c),
                Some(1)
            );
            // Semua kunci lama utuh — tidak ada rem yang dilepas.
            assert_eq!(
                map.values()
                    .filter(|(c, _)| *c == MAX_CONSECUTIVE_UNANSWERED_ASKS)
                    .count(),
                MAX_THROTTLE_KEYS
            );
        }
    }

    #[tokio::test]
    async fn ask_user_preview_matches_execute_kind() {
        let (_plugin, reg) = setup_interact();
        let tool = reg.get("ask_user").unwrap();

        // kind select tanpa options: preview tidak lagi menjanjikan dialog
        // yang execute akan tolak.
        let preview = tool.preview(&json!({ "title": "Pilih?", "kind": "select" }));
        assert!(preview.contains("invalid"), "{}", preview);

        // kind valid + argumen cocok: preview dan execute sepakat.
        let preview = tool.preview(&json!({
            "title": "Pilih?",
            "kind": "select",
            "options": ["a", "b"]
        }));
        assert!(preview.starts_with("ask_user (select):"), "{}", preview);

        // kind tak dikenal: preview jujur soal penolakan execute.
        let preview = tool.preview(&json!({ "title": "T?", "kind": "bogus" }));
        assert!(preview.contains("invalid"), "{}", preview);

        // Argumen milik kind lain: preview ikut menolak seperti execute.
        let preview = tool.preview(&json!({
            "title": "T?",
            "kind": "confirm",
            "options": ["a"]
        }));
        assert!(preview.contains("invalid"), "{}", preview);

        // Inferensi tanpa kind eksplisit tetap sama di kedua jalur.
        let preview = tool.preview(&json!({ "title": "T?", "options": ["a"] }));
        assert!(preview.starts_with("ask_user (select):"), "{}", preview);
        let preview = tool.preview(&json!({ "title": "T?" }));
        assert!(preview.starts_with("ask_user (input):"), "{}", preview);
    }

    #[tokio::test]
    async fn ask_user_truncates_unbounded_payloads() {
        // (L1) Keempat field payload dipotong ke batasnya — satu panggilan
        // model tidak boleh mengirim baris JSON raksasa ke UI.
        let (plugin, reg) = setup_interact();
        let tool = reg.get("ask_user").unwrap();

        let last_req = Arc::new(StdMutex::new(None::<UiDialogRequest>));
        let req_clone = Arc::clone(&last_req);
        plugin.set_ask_handler(Arc::new(move |req| {
            *req_clone.lock().unwrap() = Some(req.clone());
            Box::pin(async move {
                match req.kind {
                    UiDialogKind::Confirm { .. } => Ok(UiDialogAnswer::Confirmed(true)),
                    UiDialogKind::Select { options } => {
                        Ok(UiDialogAnswer::Value(options[0].clone()))
                    }
                    UiDialogKind::Input { .. } => Ok(UiDialogAnswer::Value("v".into())),
                    UiDialogKind::Editor { .. } => Ok(UiDialogAnswer::Cancelled),
                }
            })
        }));
        let take_req = || last_req.lock().unwrap().take().unwrap();

        // (1) message confirm 5000 byte -> dipotong 2000 + penanda.
        let res = tool
            .execute(&json!({
                "title": "Konfirmasi?",
                "kind": "confirm",
                "message": "x".repeat(5000)
            }))
            .await
            .unwrap();
        // (R-N6) Hasil menggemakan pemotongan.
        assert_eq!(res["truncated"], true);
        match take_req().kind {
            UiDialogKind::Confirm { message } => {
                let m = message.unwrap();
                assert!(m.starts_with(&"x".repeat(2000)), "{}", &m[..80]);
                assert!(m.contains("[terpotong, total 5000 byte]"), "{}", m);
                assert!(m.len() < 5000);
            }
            other => panic!("kind salah: {:?}", other),
        }

        // (2) item options 100 KB -> dipotong 200 + penanda; item pendek utuh.
        let res = tool
            .execute(&json!({
                "title": "Pilih?",
                "kind": "select",
                "options": ["y".repeat(100_000), "pendek"]
            }))
            .await
            .unwrap();
        assert_eq!(res["truncated"], true);
        match take_req().kind {
            UiDialogKind::Select { options } => {
                assert!(options[0].starts_with(&"y".repeat(200)));
                assert!(options[0].contains("[terpotong, total 100000 byte]"));
                assert!(options[0].len() < 100_000);
                assert_eq!(options[1], "pendek");
            }
            other => panic!("kind salah: {:?}", other),
        }

        // (3) placeholder 500 byte -> dipotong 200 + penanda.
        let res = tool
            .execute(&json!({
                "title": "Nama?",
                "kind": "input",
                "placeholder": "z".repeat(500)
            }))
            .await
            .unwrap();
        assert_eq!(res["truncated"], true);
        match take_req().kind {
            UiDialogKind::Input { placeholder } => {
                let p = placeholder.unwrap();
                assert!(p.starts_with(&"z".repeat(200)));
                assert!(p.contains("[terpotong, total 500 byte]"));
            }
            other => panic!("kind salah: {:?}", other),
        }

        // (4) prefill editor 20000 byte -> dipotong 8000 + penanda.
        let res = tool
            .execute(&json!({
                "title": "Edit?",
                "kind": "editor",
                "prefill": "w".repeat(20_000)
            }))
            .await
            .unwrap();
        assert_eq!(res["truncated"], true);
        match take_req().kind {
            UiDialogKind::Editor { prefill } => {
                let p = prefill.unwrap();
                assert!(p.starts_with(&"w".repeat(8000)));
                assert!(p.contains("[terpotong, total 20000 byte]"));
                assert!(p.len() < 20_000);
            }
            other => panic!("kind salah: {:?}", other),
        }

        // (5) Tepat di batas -> lolos utuh tanpa penanda.
        let res = tool
            .execute(&json!({
                "title": "Batas?",
                "kind": "confirm",
                "message": "b".repeat(2000)
            }))
            .await
            .unwrap();
        assert_eq!(res["truncated"], false);
        match take_req().kind {
            UiDialogKind::Confirm { message } => {
                let m = message.unwrap();
                assert_eq!(m.len(), 2000);
                assert!(!m.contains("[terpotong]"), "{}", m);
            }
            other => panic!("kind salah: {:?}", other),
        }
        let res = tool
            .execute(&json!({
                "title": "Batas opsi?",
                "kind": "select",
                "options": ["a".repeat(200)]
            }))
            .await
            .unwrap();
        assert_eq!(res["truncated"], false);
        match take_req().kind {
            UiDialogKind::Select { options } => {
                assert_eq!(options[0].len(), 200);
                assert!(!options[0].contains("[terpotong]"));
            }
            other => panic!("kind salah: {:?}", other),
        }
        // (R-T6) Tepat di batas untuk placeholder (200) dan prefill (8000).
        let res = tool
            .execute(&json!({
                "title": "Batas placeholder?",
                "kind": "input",
                "placeholder": "z".repeat(200)
            }))
            .await
            .unwrap();
        assert_eq!(res["truncated"], false);
        match take_req().kind {
            UiDialogKind::Input { placeholder } => {
                let p = placeholder.unwrap();
                assert_eq!(p.len(), 200);
                assert!(!p.contains("[terpotong]"));
            }
            other => panic!("kind salah: {:?}", other),
        }
        let res = tool
            .execute(&json!({
                "title": "Batas prefill?",
                "kind": "editor",
                "prefill": "w".repeat(8000)
            }))
            .await
            .unwrap();
        assert_eq!(res["truncated"], false);
        match take_req().kind {
            UiDialogKind::Editor { prefill } => {
                let p = prefill.unwrap();
                assert_eq!(p.len(), 8000);
                assert!(!p.contains("[terpotong]"));
            }
            other => panic!("kind salah: {:?}", other),
        }

        // (6) Multi-byte di batas -> tidak terbelah di tengah karakter.
        let res = tool
            .execute(&json!({
                "title": "Unicode?",
                "kind": "select",
                "options": ["é".repeat(150)]
            }))
            .await
            .unwrap();
        assert_eq!(res["truncated"], true);
        match take_req().kind {
            UiDialogKind::Select { options } => {
                let head = options[0].split("\n...[terpotong").next().unwrap();
                assert!(head.chars().all(|c| c == 'é'), "{}", head);
                assert_eq!(head.chars().count(), 100);
                assert!(options[0].contains("[terpotong, total 300 byte]"));
            }
            other => panic!("kind salah: {:?}", other),
        }

        // (R-T7) Varian timeout juga menggemakan pemotongan — handler yang
        // mengembalikan TimedOut, supaya keempat varian hasil terkunci.
        let (timeout_plugin, timeout_reg) = setup_interact();
        let timeout_tool = timeout_reg.get("ask_user").unwrap();
        timeout_plugin.set_ask_handler(Arc::new(move |_| {
            Box::pin(async move { Ok(UiDialogAnswer::TimedOut) })
        }));

        let res = timeout_tool
            .execute(&json!({
                "title": "Timeout terpotong?",
                "kind": "editor",
                "prefill": "w".repeat(20_000)
            }))
            .await
            .unwrap();
        assert_eq!(res["status"], "timeout");
        assert_eq!(res["truncated"], true);
        let res = timeout_tool
            .execute(&json!({
                "title": "Timeout batas?",
                "kind": "editor",
                "prefill": "w".repeat(8000)
            }))
            .await
            .unwrap();
        assert_eq!(res["status"], "timeout");
        assert_eq!(res["truncated"], false);
    }
}
