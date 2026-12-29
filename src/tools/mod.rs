//! Tool yang bisa dipanggil agen. Setiap tool mengimplementasikan trait [`Tool`]
//! (OOP-style), lalu didaftarkan ke [`ToolRegistry`].
//!
//! - [`shell`]: [`RunShell`], [`resolve_command_shell`], [`is_dangerous_shell_command`].
//! - [`fs`]: [`ReadFile`], [`WriteFile`], [`EditFile`], [`ListDir`].
//! - [`receipt`]: [`ReceiptStore`], [`RecallGetTool`] — hasil tool besar
//!   jadi blob beralamat di `~/.oopbot/data/results/`, konteks menerima receipt.

mod fs;
mod receipt;
mod shell;

#[cfg(test)]
mod tests;

pub use fs::{EditFile, ListDir, ReadFile, WriteFile};
pub use receipt::{RecallGetTool, ReceiptStore};
pub use shell::{
    is_dangerous_shell_command, resolve_command_shell, resolve_command_shell_with, RunShell,
};

use async_trait::async_trait;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::common::lossy_map::lossy_with_raw_map;

#[async_trait]
pub trait Tool: Send + Sync {
    fn name(&self) -> &'static str;
    fn description(&self) -> &'static str;
    /// JSON Schema (subset OpenAPI) untuk argumen tool.
    fn parameters(&self) -> Value;
    /// Tool yang mengubah sistem (shell, tulis file) harus dikonfirmasi user.
    fn requires_confirmation(&self) -> bool {
        false
    }
    /// Apakah pemanggilan dengan argumen spesifik ini membutuhkan konfirmasi user.
    /// Default mendelegasikan ke `requires_confirmation()`.
    fn requires_confirmation_for_args(&self, _args: &Value) -> bool {
        self.requires_confirmation()
    }
    /// Ringkasan singkat yang ditampilkan ke user sebelum/saat eksekusi.
    fn preview(&self, args: &Value) -> String {
        args.to_string()
    }
    async fn execute(&self, args: &Value) -> Result<Value, String>;

    fn declaration(&self) -> Value {
        json!({
            "name": self.name(),
            "description": self.description(),
            "parameters": self.parameters(),
        })
    }
}

pub struct ToolRegistry {
    tools: Vec<Box<dyn Tool>>,
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self { tools: Vec::new() }
    }

    /// Registry bawaan: shell + operasi file dasar.
    pub fn with_defaults() -> Self {
        let mut r = Self::new();
        r.register(Box::new(RunShell));
        r.register(Box::new(ReadFile));
        r.register(Box::new(WriteFile));
        r.register(Box::new(EditFile));
        r.register(Box::new(ListDir));
        r
    }

    pub fn register(&mut self, tool: Box<dyn Tool>) {
        self.tools.push(tool);
    }

    pub fn get(&self, name: &str) -> Option<&dyn Tool> {
        self.tools.iter().find(|t| t.name() == name).map(|t| t.as_ref())
    }

    pub fn declarations(&self) -> Vec<Value> {
        self.tools.iter().map(|t| t.declaration()).collect()
    }

    pub fn names(&self) -> Vec<&'static str> {
        self.tools.iter().map(|t| t.name()).collect()
    }
}

/// Tool aktivasi skill standar (tahap 2): parameter `name` ber-enum
/// katalog sesi; nama di luar katalog tidak bisa dipanggil. Aktivasi
/// hanya memuat instruksi — tidak menjalankan apa pun dan tidak memberi
/// izin (`allowed-tools` deklarasi saja, kartu lama tetap penegak).
/// Dedup satu set bersama jalur slash/heuristik: aktivasi kedua
/// mengembalikan penanda sudah-aktif, bukan badan lagi. Receipt guard
/// tercatat di log dan ikut di hasil tool (permukaan timeline).
pub struct ActivateSkillTool {
    skills: Vec<crate::common::skills::Skill>,
    activated: Arc<Mutex<Vec<String>>>,
}

impl ActivateSkillTool {
    pub fn new(
        skills: Vec<crate::common::skills::Skill>,
        activated: Arc<Mutex<Vec<String>>>,
    ) -> Self {
        Self { skills, activated }
    }
}

#[async_trait]
impl Tool for ActivateSkillTool {
    fn name(&self) -> &'static str {
        "activate_skill"
    }
    fn description(&self) -> &'static str {
        "Activate a catalog skill by name to load its full SKILL.md instructions. Activation grants no permission; existing confirmation cards still apply."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "enum": self.skills.iter().map(|s| s.name.clone()).collect::<Vec<_>>(),
                    "description": "Skill name from the catalog"
                }
            },
            "required": ["name"]
        })
    }
    fn preview(&self, args: &Value) -> String {
        format!("activate_skill {}", args["name"].as_str().unwrap_or("?"))
    }
    async fn execute(&self, args: &Value) -> Result<Value, String> {
        let name = str_arg(args, "name")?;
        let skill = self
            .skills
            .iter()
            .find(|s| s.name == name)
            .ok_or_else(|| format!("skill '{name}' tidak ada di katalog sesi"))?;
        let already = {
            let mut activated = self.activated.lock().unwrap_or_else(|e| e.into_inner());
            if activated.contains(&skill.name) {
                true
            } else {
                activated.push(skill.name.clone());
                false
            }
        };
        if already {
            // Dedup jujur: skill yang hilang/gagal muat dicabut dari
            // set + receipt hilang, bukan dijawab sudah-aktif.
            if crate::common::skills::load_body(skill).is_none() {
                self.activated
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .retain(|n| n != &skill.name);
                let line = crate::common::guard_receipt::record(
                    crate::common::skills::missing_line(&skill.name, "gagal-muat"),
                );
                return Err(format!(
                    "skill '{}' hilang/gagal dimuat sejak aktivasi; tanda aktif dicabut\n{line}",
                    skill.name
                ));
            }
            let line = crate::common::guard_receipt::record(
                crate::common::skills::dedup_line(skill),
            );
            return Ok(json!({
                "skill": skill.name,
                "already_active": true,
                "guard": line,
                "content": format!("[skill {} sudah aktif di sesi ini; isi tidak disuntik ulang]", skill.name),
            }));
        }
        let Some(content) = crate::common::skills::activation_payload(skill) else {
            // Gagal muat: cabut tanda aktif supaya percobaan berikutnya jujur.
            self.activated
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|n| n != &skill.name);
            return Err(format!(
                "skill '{}' gagal dimuat (SKILL.md hilang/rusak sejak discovery)",
                skill.name
            ));
        };
        let line = crate::common::guard_receipt::record(
            crate::common::skills::activation_line(skill, "tool"),
        );
        Ok(json!({
            "skill": skill.name,
            "source": skill.source.label(),
            "already_active": false,
            "guard": line,
            "content": content,
        }))
    }
}

// ---------------------------------------------------------------------------
// Helper bersama untuk implementasi tool
// ---------------------------------------------------------------------------

/// Batas byte hasil tool utuh yang masuk konteks model dalam satu
/// bentuk truncasi (PR2 pengoptimalan guard). Nilai ini sama dengan
/// cap field terbesar yang sudah ada (`read_file`/`fetch_page`
/// 100_000 byte), tapi cap itu menilai field mentah sedangkan cap
/// konteks menilai serialisasi JSON — escaping bisa mendorong field
/// yang utuh di bawah cap-nya melewati cap konteks. Karena itu hasil
/// objek yang melewati batas ini dipotong pada field string
/// terpanjangnya saja (struktur utuh), bukan dibungkus wrapper yang
/// membuang tengah dan strukturnya; wrapper hanya cadangan bila
/// penyusutan field tidak bisa memuatnya. Jalur tanpa receipt store
/// (CLI lean) atau tulis blob receipt gagal yang kena; bila receipt
/// store terpasang, hasil >4_096 byte sudah jadi receipt beralamat
/// lebih dulu dan `recall_get` tetap jalan keluar untuk isi utuh.
pub const MAX_TOOL_RESULT_CONTEXT_BYTES: usize = 100_000;

/// Label truncasi hasil tool, satu bentuk di semua titik:
/// `[terpotong: menampilkan A dari B byte, tengah C byte dibuang]`
/// dengan A = byte asli yang benar-benar ditampilkan (kepala+ekor),
/// B = byte asli total, C = B - A. Angka-angkanya byte, bukan
/// karakter, dan selalu cocok: A + C == B.
fn truncation_label(shown_bytes: usize, total_bytes: usize) -> String {
    format!(
        "[terpotong: menampilkan {} dari {} byte, tengah {} byte dibuang]",
        shown_bytes,
        total_bytes,
        total_bytes.saturating_sub(shown_bytes)
    )
}

/// Kepala+ekor dari kandidat `head`/`tail` (masing-masing awalan dan
/// akhiran teks asli; boleh lebih panjang dari anggaran) dengan total
/// asli `total_bytes`. Hasil akhir — label termasuk — tidak melebihi
/// `max_bytes`, kecuali `max_bytes` lebih kecil dari labelnya sendiri:
/// di situ kejujuran label menang atas batas, karena potongan tanpa
/// label adalah data hilang diam-diam. Pembagian anggaran 2/3 kepala,
/// 1/3 ekor (pola compactor yang sudah ada), dipotong di batas
/// karakter UTF-8 yang valid.
pub fn truncate_head_tail_text(
    head: &str,
    tail: &str,
    total_bytes: usize,
    max_bytes: usize,
) -> String {
    truncate_head_tail_bytes(head.as_bytes(), tail.as_bytes(), total_bytes, max_bytes)
}


/// Seperti [`truncate_head_tail_text`] tapi kandidat kepala/ekor byte
/// mentah (output shell bisa non-UTF8). Anggaran tampilan dihitung
/// dari teks lossy yang benar-benar masuk konteks, sedangkan A pada
/// label adalah byte MENTAH yang terwakili potongan tampil itu —
/// bukan panjang string lossy-nya.
pub fn truncate_head_tail_bytes(
    head: &[u8],
    tail: &[u8],
    total_bytes: usize,
    max_bytes: usize,
) -> String {
    if total_bytes <= max_bytes {
        return String::from_utf8_lossy(head).into_owned();
    }
    let probe = truncation_label(max_bytes, total_bytes);
    let Some(content_budget) = max_bytes.checked_sub(probe.len() + 2) else {
        return truncation_label(0, total_bytes);
    };
    let head_budget = (content_budget * 2) / 3;
    let tail_budget = content_budget - head_budget;
    let (head_text, head_map) = lossy_with_raw_map(head);
    let (tail_text, tail_map) = lossy_with_raw_map(tail);
    // Batas karakter terakhir yang muat anggaran kepala.
    let &(head_end, head_raw) = head_map
        .iter()
        .take_while(|&&(off, _)| off <= head_budget)
        .last()
        .unwrap_or(&(0, 0));
    // Batas karakter pertama yang membuat ekor tampil muat anggaran.
    let tail_floor = tail_text.len().saturating_sub(tail_budget);
    let &(tail_start, tail_raw_start) = tail_map
        .iter()
        .find(|&&(off, _)| off >= tail_floor)
        .unwrap_or(&(tail_text.len(), tail.len()));
    let shown_raw = head_raw + (tail.len() - tail_raw_start);
    format!(
        "{}\n{}\n{}",
        &head_text[..head_end],
        truncation_label(shown_raw, total_bytes),
        &tail_text[tail_start..]
    )
}

/// Satu fungsi truncasi teks hasil tool: kepala+ekor, label byte asli
/// (lihat [`truncate_head_tail_text`]). Teks di bawah batas lolos utuh
/// tanpa label.
pub fn truncate_tool_result_text(s: &str, max_bytes: usize) -> String {
    truncate_head_tail_text(s, s, s.len(), max_bytes)
}

/// Kumpulkan semua field string di dalam nilai (rekursif objek/array).
fn collect_strings_mut<'a>(value: &'a mut Value, out: &mut Vec<&'a mut String>) {
    match value {
        Value::String(s) => out.push(s),
        Value::Array(items) => {
            for item in items {
                collect_strings_mut(item, out);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                collect_strings_mut(item, out);
            }
        }
        _ => {}
    }
}

/// Susutkan hasil objek sampai serialisasinya muat `max_bytes` dengan
/// memotong field string terpanjangnya (kepala+ekor berlabel byte asli
/// field itu), sampai 16 field per iterasi supaya distribusi banyak
/// field sedang (mis. 100 x 200 byte) tidak kehabisan fuel. Struktur
/// dan field lain utuh; `truncated` disisipkan/dibalik jujur jadi
/// `true` walau field-nya belum ada (panjang sisipannya ikut dihitung
/// terhadap cap). Mengembalikan None bila tidak ada field string yang
/// bisa menyerap kelebihan itu — pemanggil jatuh ke wrapper teks.
fn shrink_object_fields_to_fit(result: &Value, max_bytes: usize) -> Option<Value> {
    if !result.is_object() {
        return None;
    }
    let mut shrunk = result.clone();
    let mut changed = false;
    for _ in 0..64 {
        let serialized_len = serde_json::to_string(&shrunk).ok()?.len();
        if serialized_len <= max_bytes {
            if !changed {
                return Some(shrunk);
            }
            // Flag jujur: sisipkan bila belum ada, balik false -> true.
            // Sisipan menambah panjang; bila itu menembus cap, lanjut
            // menyusutkan dengan flag sudah terpasang.
            let flag_ok = shrunk.get("truncated").and_then(Value::as_bool) == Some(true);
            if flag_ok {
                return Some(shrunk);
            }
            if let Some(map) = shrunk.as_object_mut() {
                map.insert("truncated".to_string(), json!(true));
            }
            if serde_json::to_string(&shrunk).ok()?.len() <= max_bytes {
                return Some(shrunk);
            }
            continue;
        }
        let excess = serialized_len - max_bytes;
        let mut fields = Vec::new();
        collect_strings_mut(&mut shrunk, &mut fields);
        fields.retain(|s| s.len() > 160);
        if fields.is_empty() {
            return None;
        }
        fields.sort_by_key(|s| std::cmp::Reverse(s.len()));
        fields.truncate(16);
        let per_field = excess / fields.len() + 128;
        for field in fields {
            // Menghapus `per_field` byte mentah menurunkan serialisasi
            // setidaknya sebanyak itu (escaping hanya menambah), label
            // truncasi di dalam anggaran field.
            let target = field
                .len()
                .saturating_sub(per_field)
                .max(160)
                .min(field.len() - 1);
            *field = truncate_tool_result_text(&field.clone(), target);
        }
        changed = true;
    }
    None
}

/// Terapkan bentuk truncasi yang sama pada hasil tool utuh di titik
/// hasil masuk konteks. Hasil yang serialisasi JSON-nya muat lolos
/// apa adanya (nilai, bukan teks). Hasil objek yang tidak muat
/// disusutkan pada field string terpanjangnya (struktur utuh — field
/// yang utuh di bawah cap field-nya tidak lagi dibuang tengahnya
/// hanya karena escaping mendorong serialisasi melewati cap konteks).
/// Bila itu tidak bisa, hasil TIDAK dikirim sebagai JSON terpotong
/// yang pura-pura JSON: ia dibungkus objek penanda berisi teks
/// kepala+ekor dari serialisasi aslinya, berlabel byte asli
/// serialisasi itu, dan teksnya sendiri bukan JSON yang valid.
/// Ukuran akhir terserialisasi pun dijaga tidak melebihi `max_bytes`
/// (escaping JSON dihitung, bukan diabaikan).
pub fn truncate_tool_result_for_context(result: Value, max_bytes: usize) -> Value {
    let Ok(serialized) = serde_json::to_string(&result) else {
        return result;
    };
    if serialized.len() <= max_bytes {
        return result;
    }
    if let Some(shrunk) = shrink_object_fields_to_fit(&result, max_bytes) {
        return shrunk;
    }
    const MARKER: &str = "[hasil tool terpotong: teks berikut bukan JSON utuh]\n";
    let mut inner_budget = max_bytes;
    loop {
        let text = format!(
            "{}{}",
            MARKER,
            truncate_tool_result_text(&serialized, inner_budget)
        );
        let wrapped = json!({ "truncated": true, "text": text });
        let wrapped_len = serde_json::to_string(&wrapped)
            .map(|s| s.len())
            .unwrap_or(usize::MAX);
        if wrapped_len <= max_bytes || inner_budget <= MARKER.len() + 128 {
            return wrapped;
        }
        // Kecilkan anggaran isi sebanding kelebihan escaping; selalu
        // berkurang minimal 1 supaya loop pasti berhenti.
        let scaled = inner_budget.saturating_mul(max_bytes) / wrapped_len.max(1);
        inner_budget = scaled.min(inner_budget - 1).max(MARKER.len() + 128);
    }
}

/// Potong string di batas karakter UTF-8 yang valid. Ini cap payload
/// UI/preview (dialog `ask_user`, judul, pratinjau perintah) — BUKAN
/// bentuk truncasi hasil tool ke konteks; untuk itu pakai
/// [`truncate_tool_result_text`] / [`truncate_tool_result_for_context`].
pub fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n...[terpotong, total {} byte]", &s[..end], s.len())
}

/// Ekspansi `~` ke $HOME (berguna di Termux).
pub fn expand_path(p: &str) -> PathBuf {
    if p == "~" || p.starts_with("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(p.trim_start_matches('~').trim_start_matches('/'));
        }
    }
    PathBuf::from(p)
}

pub(super) fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args[key]
        .as_str()
        .ok_or_else(|| format!("argumen '{}' (string) wajib diisi", key))
}
