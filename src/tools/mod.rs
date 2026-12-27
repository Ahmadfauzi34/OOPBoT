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

// ---------------------------------------------------------------------------
// Helper bersama untuk implementasi tool
// ---------------------------------------------------------------------------

/// Batas byte hasil tool utuh yang masuk konteks model dalam satu
/// bentuk truncasi (PR2 pengoptimalan guard). Nilai ini bukan cap baru
/// yang lebih ketat: ia sama dengan cap field terbesar yang sudah ada
/// (`read_file`/`fetch_page` 100_000 byte). Hasil di atasnya — jalur
/// tanpa receipt store (CLI lean) atau tulis blob receipt gagal —
/// dipotong kepala+ekor berlabel byte asli, bukan dibiarkan meledakkan
/// konteks dan bukan pula pura-pura utuh. Bila receipt store terpasang,
/// hasil >4_096 byte sudah jadi receipt beralamat lebih dulu dan
/// `recall_get` tetap jalan keluar untuk isi utuh.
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
    if total_bytes <= max_bytes {
        return head.to_string();
    }
    // Probe label dengan digit terbanyak yang mungkin (A = max_bytes,
    // C = total) supaya anggaran isi tidak pernah membuat hasil akhir
    // melewati max_bytes sesudah label asli dipasang.
    let probe = truncation_label(max_bytes, total_bytes);
    let Some(content_budget) = max_bytes.checked_sub(probe.len() + 2) else {
        return truncation_label(0, total_bytes);
    };
    let head_budget = (content_budget * 2) / 3;
    let tail_budget = content_budget - head_budget;
    let mut head_end = head_budget.min(head.len());
    while head_end > 0 && !head.is_char_boundary(head_end) {
        head_end -= 1;
    }
    let mut tail_start = tail.len().saturating_sub(tail_budget);
    while tail_start < tail.len() && !tail.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    let shown = head_end + (tail.len() - tail_start);
    format!(
        "{}\n{}\n{}",
        &head[..head_end],
        truncation_label(shown, total_bytes),
        &tail[tail_start..]
    )
}

/// Satu fungsi truncasi teks hasil tool: kepala+ekor, label byte asli
/// (lihat [`truncate_head_tail_text`]). Teks di bawah batas lolos utuh
/// tanpa label.
pub fn truncate_tool_result_text(s: &str, max_bytes: usize) -> String {
    truncate_head_tail_text(s, s, s.len(), max_bytes)
}

/// Terapkan bentuk truncasi yang sama pada hasil tool utuh di titik
/// hasil masuk konteks. Hasil yang serialisasi JSON-nya muat lolos
/// apa adanya (nilai, bukan teks). Hasil yang tidak muat TIDAK
/// dikirim sebagai JSON terpotong yang pura-pura JSON: ia dibungkus
/// objek penanda berisi teks kepala+ekor dari serialisasi aslinya,
/// berlabel byte asli serialisasi itu, dan teksnya sendiri bukan
/// JSON yang valid. Ukuran wrapper terserialisasi pun dijaga tidak
/// melebihi `max_bytes` (escaping JSON dihitung, bukan diabaikan).
pub fn truncate_tool_result_for_context(result: Value, max_bytes: usize) -> Value {
    let Ok(serialized) = serde_json::to_string(&result) else {
        return result;
    };
    if serialized.len() <= max_bytes {
        return result;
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
