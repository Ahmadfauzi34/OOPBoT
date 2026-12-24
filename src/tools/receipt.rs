//! Receipt hasil tool besar + `recall_get` (plan log/konteks tahap A,
//! workspace native tahap C).
//!
//! Hasil tool di atas ambang tidak masuk konteks utuh: isi penuhnya
//! disimpan sebagai blob beralamat di `~/.oopbot/data/results/<sesi>/`
//! dan konteks menerima receipt ringkas deterministik (id, tool,
//! ukuran, ringkasan, kepala/ekor). Detail diambil kembali per potongan
//! berposisi lewat `recall_get`, ber-cap engine. Terpotong di konteks
//! tidak lagi berarti hilang.
//!
//! Scope chat sendiri: blob tinggal di folder hash sesi pemiliknya dan
//! `recall_get` hanya mencari di folder sesi aktif — id milik chat lain
//! menolak identik dengan id tak dikenal (pola kepemilikan jadwal).
//! Store hanya dipasang permukaan RPC persistent dengan rumah `.oopbot`;
//! CLI lean tidak memasangnya (hasil tetap inline seperti sebelumnya)
//! dan tidak mendaftarkan `recall_get`.

use super::Tool;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Ambang receipt: hasil tool dengan serialisasi di atas ini jadi blob.
pub const RECEIPT_THRESHOLD_BYTES: usize = 4_096;

/// Cap karakter isi per panggilan `recall_get`, ditegakkan engine.
const MAX_RECALL_CHARS: usize = 4_000;

/// Cap kepala/ekor pada receipt (karakter per sisi).
const HEAD_TAIL_CHARS: usize = 300;

const UNKNOWN_RECEIPT: &str = "receipt tidak dikenal";

pub struct ReceiptStore {
    /// `~/.oopbot/data/results`
    root: PathBuf,
    /// Sesi aktif pemilik scope; diperbarui permukaan RPC tiap sesi dimuat.
    session: Mutex<String>,
    counter: AtomicU64,
}

impl ReceiptStore {
    /// Store hanya untuk rumah sendiri (config dir bernama `.oopbot`,
    /// guard yang sama dengan seed + konteks rumah). `None` selain itu.
    pub fn for_home(config_dir: &std::path::Path) -> Option<Arc<Self>> {
        if config_dir.file_name().is_none_or(|name| name != ".oopbot") {
            return None;
        }
        Some(Arc::new(Self {
            root: config_dir.join("data").join("results"),
            session: Mutex::new(String::new()),
            counter: AtomicU64::new(0),
        }))
    }

    pub fn set_session(&self, session_id: &str) {
        *self.session.lock().unwrap_or_else(|e| e.into_inner()) = session_id.to_string();
    }

    fn session_dir(&self, session_id: &str) -> PathBuf {
        self.root.join(session_scope(session_id))
    }

    /// Hasil kecil (dan `recall_get` sendiri, agar tidak rekursif) tetap
    /// inline. Hasil besar disimpan blob + diganti receipt; bila tulis
    /// blob gagal, hasil utuh dikembalikan apa adanya — receipt tidak
    /// boleh menghilangkan data yang gagal ia simpan.
    pub fn maybe_receipt(&self, session_id: &str, tool_name: &str, result: Value) -> Value {
        if tool_name == "recall_get" || session_id.is_empty() {
            return result;
        }
        let Ok(blob) = serde_json::to_string_pretty(&result) else {
            return result;
        };
        if blob.len() <= RECEIPT_THRESHOLD_BYTES {
            return result;
        }
        let id = format!(
            "r-{}-{}-{:08x}",
            crate::common::time::epoch_ms(),
            self.counter.fetch_add(1, Ordering::SeqCst),
            fnv1a(blob.as_bytes()) as u32
        );
        let dir = self.session_dir(session_id);
        if std::fs::create_dir_all(&dir).is_err()
            || std::fs::write(dir.join(format!("{id}.json")), &blob).is_err()
        {
            return result;
        }
        receipt_value(&id, tool_name, &result, &blob)
    }

    /// Potongan blob sesi aktif berposisi. Id asing, id tak dikenal, dan
    /// id berbentuk traversal menolak dengan pesan yang sama persis.
    pub fn get(&self, id: &str, offset_chars: usize, max_chars: usize) -> Result<Value, String> {
        if !valid_receipt_id(id) {
            return Err(UNKNOWN_RECEIPT.to_string());
        }
        let session = self
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if session.is_empty() {
            return Err(UNKNOWN_RECEIPT.to_string());
        }
        let blob = std::fs::read_to_string(self.session_dir(&session).join(format!("{id}.json")))
            .map_err(|_| UNKNOWN_RECEIPT.to_string())?;
        let total_chars = blob.chars().count();
        let cap = max_chars.clamp(1, MAX_RECALL_CHARS);
        let content: String = blob.chars().skip(offset_chars).take(cap).collect();
        let shown = content.chars().count();
        let end = offset_chars.saturating_add(shown).min(total_chars);
        Ok(json!({
            "id": id,
            "offset_chars": offset_chars.min(total_chars),
            "end_chars": end,
            "total_chars": total_chars,
            "truncated": end < total_chars,
            "next_offset_chars": (end < total_chars).then_some(end),
            "content": content,
        }))
    }
}

fn receipt_value(id: &str, tool_name: &str, result: &Value, blob: &str) -> Value {
    let total_chars = blob.chars().count();
    let head: String = blob.chars().take(HEAD_TAIL_CHARS).collect();
    let tail: String = blob
        .chars()
        .skip(total_chars.saturating_sub(HEAD_TAIL_CHARS))
        .collect();
    json!({
        "receipt": true,
        "id": id,
        "tool": tool_name,
        "bytes": blob.len(),
        "lines": blob.lines().count(),
        "summary": summarize(result),
        "head": head,
        "tail": tail,
        "hint": "Full result stored outside context. Use recall_get with this id \
                 (offset_chars/max_chars) to read exact slices; do not guess the middle.",
    })
}

/// Ringkasan deterministik tanpa model: kunci tingkat atas + status/exit
/// bila ada. Tidak pernah mengarang isi tengah.
fn summarize(result: &Value) -> String {
    match result {
        Value::Object(map) => {
            let mut parts = Vec::new();
            for key in ["status", "exit_code", "exitCode", "error"] {
                if let Some(v) = map.get(key) {
                    let text = match v {
                        Value::String(s) => s.chars().take(120).collect::<String>(),
                        other => other.to_string(),
                    };
                    parts.push(format!("{key}={text}"));
                }
            }
            let keys: Vec<&str> = map.keys().take(12).map(String::as_str).collect();
            parts.push(format!("keys: {}", keys.join(", ")));
            parts.join("; ")
        }
        Value::Array(items) => format!("array of {} items", items.len()),
        Value::String(s) => format!("text, {} chars", s.chars().count()),
        other => format!("{other}"),
    }
}

fn valid_receipt_id(id: &str) -> bool {
    id.len() <= 64
        && id.starts_with("r-")
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Folder scope sesi: hash id sesi, bukan id mentah — path tidak
/// membocorkan identitas sesi dan tidak bisa di-traversal dari id.
fn session_scope(session_id: &str) -> String {
    format!("s-{:016x}", fnv1a(session_id.as_bytes()))
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

pub struct RecallGetTool {
    store: Arc<ReceiptStore>,
}

impl RecallGetTool {
    pub fn new(store: Arc<ReceiptStore>) -> Self {
        Self { store }
    }
}

#[async_trait]
impl Tool for RecallGetTool {
    fn name(&self) -> &'static str {
        "recall_get"
    }

    fn description(&self) -> &'static str {
        "Read an exact slice of a stored large tool result by its receipt id. \
         Large tool results arrive as a receipt (id, size, summary, head/tail) \
         instead of flooding context; use this to fetch the part you need. \
         Returns at most 4000 chars per call with position and total; pass \
         next_offset_chars as offset_chars to continue. Only receipts from \
         this chat exist here — foreign and unknown ids refuse identically."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "id": {
                    "type": "string",
                    "description": "Receipt id from a large tool result."
                },
                "offset_chars": {
                    "type": "integer",
                    "description": "Character offset to start from (default 0)."
                },
                "max_chars": {
                    "type": "integer",
                    "description": "Characters to return, capped at 4000 by the engine."
                }
            },
            "required": ["id"]
        })
    }

    fn preview(&self, args: &Value) -> String {
        format!("recall_get {}", args["id"].as_str().unwrap_or("?"))
    }

    async fn execute(&self, args: &Value) -> Result<Value, String> {
        let id = super::str_arg(args, "id")?;
        let offset = args["offset_chars"].as_u64().unwrap_or(0) as usize;
        let max = args["max_chars"]
            .as_u64()
            .unwrap_or(MAX_RECALL_CHARS as u64) as usize;
        self.store.get(id, offset, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(tag: &str) -> (PathBuf, Arc<ReceiptStore>) {
        let dir = std::env::temp_dir().join(format!("oopbot-receipt-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let home = dir.join(".oopbot");
        std::fs::create_dir_all(&home).unwrap();
        let store = ReceiptStore::for_home(&home).unwrap();
        (home, store)
    }

    #[test]
    fn large_result_becomes_receipt_and_middle_slice_is_exact() {
        let (home, store) = temp_store("large");
        store.set_session("chat-a");
        let big = "x".repeat(100_000);
        let receipt = store.maybe_receipt(
            "chat-a",
            "run_shell",
            json!({ "status": "ok", "stdout": big }),
        );
        assert_eq!(receipt["receipt"], json!(true), "{receipt:.200}");
        assert!(
            serde_json::to_string(&receipt).unwrap().len() <= RECEIPT_THRESHOLD_BYTES,
            "receipt itself bloats context"
        );
        let id = receipt["id"].as_str().unwrap().to_string();
        // Blob beralamat di data/results folder scope sesi.
        let blob_path = home
            .join("data/results")
            .join(session_scope("chat-a"))
            .join(format!("{id}.json"));
        let blob = std::fs::read_to_string(&blob_path).unwrap();
        assert!(blob.len() > 100_000);

        // Potongan tengah persis sama dengan aslinya, berposisi jujur.
        let slice = store.get(&id, 50_000, 500).unwrap();
        let expected: String = blob.chars().skip(50_000).take(500).collect();
        assert_eq!(slice["content"].as_str().unwrap(), expected);
        assert_eq!(slice["offset_chars"], json!(50_000));
        assert_eq!(slice["truncated"], json!(true));
        assert_eq!(slice["next_offset_chars"], json!(50_500));
    }

    #[test]
    fn foreign_and_unknown_ids_refuse_identically() {
        let (_home, store) = temp_store("scope");
        store.set_session("chat-a");
        let receipt = store.maybe_receipt(
            "chat-a",
            "read_file",
            json!({ "content": "y".repeat(10_000) }),
        );
        let id = receipt["id"].as_str().unwrap().to_string();
        assert!(store.get(&id, 0, 10).is_ok());

        // Chat lain: id yang sama tidak terlihat, pesan sama persis
        // dengan id tak dikenal maupun traversal.
        store.set_session("chat-b");
        let foreign = store.get(&id, 0, 10).unwrap_err();
        let unknown = store.get("r-0-0-deadbeef", 0, 10).unwrap_err();
        let traversal = store.get("../chat-a", 0, 10).unwrap_err();
        assert_eq!(foreign, unknown);
        assert_eq!(foreign, traversal);
    }

    #[test]
    fn small_results_and_recall_itself_stay_inline() {
        let (_home, store) = temp_store("small");
        let small = json!({ "ok": true });
        assert_eq!(
            store.maybe_receipt("chat-a", "run_shell", small.clone()),
            small
        );
        let big_recall = json!({ "content": "z".repeat(10_000) });
        assert_eq!(
            store.maybe_receipt("chat-a", "recall_get", big_recall.clone()),
            big_recall,
            "recall_get must not receipt itself"
        );
    }

    #[test]
    fn recall_cap_is_enforced_by_engine() {
        let (_home, store) = temp_store("cap");
        store.set_session("chat-a");
        let receipt = store.maybe_receipt(
            "chat-a",
            "run_shell",
            json!({ "stdout": "w".repeat(50_000) }),
        );
        let id = receipt["id"].as_str().unwrap();
        let slice = store.get(id, 0, 999_999).unwrap();
        assert_eq!(
            slice["content"].as_str().unwrap().chars().count(),
            MAX_RECALL_CHARS
        );
    }

    #[test]
    fn custom_config_dir_gets_no_store() {
        let dir =
            std::env::temp_dir().join(format!("oopbot-receipt-custom-{}", std::process::id()));
        assert!(ReceiptStore::for_home(&dir).is_none());
    }
}
