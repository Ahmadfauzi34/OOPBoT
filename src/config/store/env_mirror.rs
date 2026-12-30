//! Seam cermin `.env` (Fase B seam pertama, C3): variabel
//! provider, snapshot/rollback, dan sinkron cermin 0o600.
//! Debt logout variabel kustom diperbaiki di sini + auth_write
//! (pengecualian dua berkas Ahmad): variabel kustom yang
//! tercatat di entri auth ikut rotasi/logout hanya bila
//! nilainya masih kunci lama. `env_vars_for_provider` katalog
//! provider ikut karena hanya dipakai sinkron — utang kohesi
//! tercatat.

use crate::common::fs::write_text_atomic;
use std::path::{Path, PathBuf};

/// Variabel `.env` cermin provider dikenal, satu tabel supaya
/// daftar katalog untuk pengecualian pindai tidak drift dari
/// daftar sinkron. `.env` adalah cermin tersinkron 0o600 untuk
/// CLI lean, bukan sumber kedua yang tertinggal: rotasi
/// memperbaruinya, logout menghapusnya.
const PROVIDER_ENV_VARS: &[(&str, &[&str])] = &[
    ("google", &["GEMINI_API_KEY", "GOOGLE_API_KEY"]),
    ("anthropic", &["ANTHROPIC_API_KEY"]),
    ("openai", &["OPENAI_API_KEY"]),
    ("openai-codex", &["OPENAI_API_KEY"]),
    ("openrouter", &["OPENROUTER_API_KEY"]),
    ("zai", &["ZAI_API_KEY"]),
    ("kimi", &["KIMI_API_KEY"]),
    ("kimi-coding", &["KIMI_API_KEY"]),
    ("deepseek", &["DEEPSEEK_API_KEY"]),
];

fn env_vars_for_provider(provider_id: &str) -> &'static [&'static str] {
    PROVIDER_ENV_VARS
        .iter()
        .find(|(id, _)| *id == provider_id)
        .map(|(_, vars)| *vars)
        .unwrap_or(&[])
}

fn is_catalog_env_var(var: &str) -> bool {
    PROVIDER_ENV_VARS
        .iter()
        .any(|(_, vars)| vars.contains(&var))
}

/// Nama variabel `.env` yang masuk akal dicatat: bentuk nama
/// lingkungan biasa, bukan sisa parsing baris komentar/aneh.
pub(super) fn is_env_var_name(var: &str) -> bool {
    let mut chars = var.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Nama/nilai/komentar-sebaris satu baris `.env`, parsing yang
/// sama untuk sinkron dan pindai (`export `, kutip, komentar
/// sebaris) supaya yang tercatat persis yang nanti
/// disinkronkan. Komentar sebaris hanya sesudah spasi
/// (`KEY=nilai # catatan`) atau sesudah kutip penutup; `#`
/// di dalam nilai berkutip atau menempel nilai bukan komentar.
/// Komentar dikembalikan supaya penulisan ulang sinkron tidak
/// menghapus catatan pengguna.
fn parse_env_line(line: &str) -> Option<(&str, &str, Option<&str>)> {
    let line = line.trim();
    if line.starts_with('#') {
        return None;
    }
    let (name, raw) = line.split_once('=')?;
    let name = name.trim().trim_start_matches("export ").trim();
    let raw = raw.trim();
    if let Some(quote) = raw.chars().next().filter(|c| *c == '"' || *c == '\'') {
        if let Some(end) = raw[quote.len_utf8()..].find(quote) {
            let value = &raw[quote.len_utf8()..quote.len_utf8() + end];
            let rest = raw[quote.len_utf8() + end + quote.len_utf8()..].trim();
            let comment = rest.starts_with('#').then_some(rest);
            return Some((name, value, comment));
        }
    }
    let mut value = raw;
    let mut comment = None;
    for (i, c) in raw.char_indices() {
        if c == '#' && i > 0 && raw[..i].ends_with(|p: char| p.is_whitespace()) {
            value = raw[..i].trim_end();
            comment = Some(&raw[i..]);
            break;
        }
    }
    Some((
        name,
        value.trim_matches('"').trim_matches('\''),
        comment,
    ))
}

/// Baris tulis-ulang sinkron: nilai baru, komentar sebaris
/// pengguna dipertahankan.
fn env_line(var: &str, key: &str, comment: Option<&str>) -> String {
    match comment {
        Some(comment) => format!("{}={} {}", var, key, comment),
        None => format!("{}={}", var, key),
    }
}

/// Nama variabel kustom di berkas cermin yang nilainya sama
/// dengan `key`, di luar katalog provider dan
/// `OOPBOT_API_KEY` (keduanya sudah ditangani sinkron).
/// Nama variabel kustom tidak ada di konfigurasi provider;
/// pindai nilai ini satu-satunya sumbernya. Batas: variabel
/// lain yang kebetulan bernilai sama ikut tercatat sebagai
/// cermin kunci ini — gerbang nilai == kunci lama di sinkron
/// yang menjaga penghapusan/pembaruannya. Berkas tak terbaca
/// dilewati di sini; sinkron sesudahnya gagal keras seperti
/// sekarang.
pub(super) fn env_vars_holding_key(config_dir: &Path, key: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for path in env_file_paths(config_dir) {
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        for line in content.lines() {
            let Some((var, value, _)) = parse_env_line(line) else {
                continue;
            };
            if value == key
                && var != "OOPBOT_API_KEY"
                && !is_catalog_env_var(var)
                && is_env_var_name(var)
                && !found.iter().any(|f| f == var)
            {
                found.push(var.to_string());
            }
        }
    }
    found
}

fn env_file_paths(config_dir: &Path) -> Vec<PathBuf> {
    let mut paths = vec![config_dir.join(".env"), config_dir.join("system/.env")];
    if let Ok(home) = std::env::var("HOME") {
        paths.push(PathBuf::from(home).join(".config/oopbot/.env"));
    }
    paths.sort();
    paths.dedup();
    paths
}

/// Snapshot cermin `.env` yang ada, untuk rollback bila langkah
/// sesudah sinkron (tulis auth/purge) gagal: auth dan cermin
/// tidak boleh berpisah diam-diam (Major Lina).
fn env_mirror_snapshot(config_dir: &Path) -> Vec<(PathBuf, bool, Option<String>)> {
    env_file_paths(config_dir)
        .into_iter()
        .map(|path| {
            let existed = path.symlink_metadata().is_ok();
            let content = std::fs::read_to_string(&path).ok();
            (path, existed, content)
        })
        .collect()
}

/// Error sinkron/rollback menyebut path berkas cermin yang
/// gagal (debt C3 rollback-menyebut-path), tanpa nilai kunci:
/// receipt kegagalan harus bisa ditindaklanjuti pengguna.
fn env_path_error(path: &Path, e: std::io::Error) -> std::io::Error {
    std::io::Error::new(
        e.kind(),
        format!("cermin .env {} gagal: {}", path.display(), e),
    )
}

/// Kembalikan cermin ke snapshot; path yang gagal dikembalikan
/// supaya receipt error asal menyebutnya, bukan ditelan diam.
fn env_mirror_restore(snapshot: &[(PathBuf, bool, Option<String>)]) -> Vec<PathBuf> {
    let mut failed = Vec::new();
    for (path, existed, content) in snapshot {
        let result = match content {
            Some(text) => write_text_atomic(path, text, Some(0o600)),
            // Hanya hapus yang memang tidak ada saat snapshot;
            // berkas ada tapi tak terbaca tidak boleh dihapus
            // rollback.
            None if !existed => match std::fs::remove_file(path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            },
            None => Ok(()),
        };
        if result.is_err() {
            failed.push(path.clone());
        }
    }
    failed
}

/// Tempel path rollback yang gagal ke error asal; error asal
/// tetap yang utama, receipt-nya yang dilengkapi.
fn with_rollback_receipt(e: std::io::Error, failed: Vec<PathBuf>) -> std::io::Error {
    if failed.is_empty() {
        return e;
    }
    let paths: Vec<String> = failed.iter().map(|p| p.display().to_string()).collect();
    std::io::Error::new(
        e.kind(),
        format!(
            "{}; rollback cermin .env gagal untuk: {}",
            e,
            paths.join(", ")
        ),
    )
}

/// Sinkron cermin dulu, baru langkah otoritatif `step`; gagal di
/// mana pun mengembalikan cermin ke snapshot. Urutan lama (auth
/// berubah, sinkron gagal) meninggalkan kunci lama hidup di
/// `.env` sesudah rotasi/logout dinyatakan gagal.
pub(super) fn with_env_mirror_synced<T>(
    config_dir: &Path,
    provider_id: &str,
    old_key: Option<&str>,
    new_key: Option<&str>,
    // Variabel kustom tercatat di entri auth (envMirrorVars):
    // diperlakukan seperti OOPBOT_API_KEY di sinkron.
    recorded_vars: &[String],
    // Err((committed, e)): committed=true berarti auth otoritatif
    // sudah tertulis — cermin .env yang sudah sinkron TIDAK
    // di-rollback ke kunci lama (re-audit delta5 M3: auth/cermin
    // berpisah dan retry provider kustom tidak menyembuhkannya).
    step: impl FnOnce() -> Result<T, (bool, std::io::Error)>,
) -> std::io::Result<T> {
    let snapshot = env_mirror_snapshot(config_dir);
    if let Err(e) = sync_env_mirror(config_dir, provider_id, old_key, new_key, recorded_vars) {
        let failed = env_mirror_restore(&snapshot);
        return Err(with_rollback_receipt(e, failed));
    }
    match step() {
        Ok(v) => Ok(v),
        Err((true, e)) => Err(e),
        Err((false, e)) => {
            let failed = env_mirror_restore(&snapshot);
            Err(with_rollback_receipt(e, failed))
        }
    }
}

/// Sinkronkan cermin `.env`: `Some(key)` menulis variabel
/// provider dikenal (hanya berkas yang sudah ada), `None`
/// menghapusnya. `OOPBOT_API_KEY` dan variabel kustom
/// tercatat hanya disentuh bila nilainya sama dengan kunci
/// lama — variabel itu bisa milik provider lain, dan nilai
/// yang sudah diganti pengguna bukan cermin kunci ini lagi.
fn sync_env_mirror(
    config_dir: &Path,
    provider_id: &str,
    old_key: Option<&str>,
    new_key: Option<&str>,
    recorded_vars: &[String],
) -> std::io::Result<()> {
    let known = env_vars_for_provider(provider_id);
    for path in env_file_paths(config_dir) {
        if !path.exists() {
            continue;
        }
        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(env_path_error(&path, e)),
        };
        let mut lines: Vec<String> = Vec::new();
        let mut wrote_known = false;
        for line in content.lines() {
            if let Some((var, value, comment)) = parse_env_line(line) {
                if known.contains(&var) {
                    if let Some(key) = new_key {
                        if !wrote_known {
                            lines.push(env_line(known[0], key, comment));
                            wrote_known = true;
                        }
                    }
                    continue;
                }
                if (var == "OOPBOT_API_KEY" || recorded_vars.iter().any(|r| r == var))
                    && old_key.is_some()
                    && Some(value) == old_key
                {
                    if let Some(key) = new_key {
                        lines.push(env_line(var, key, comment));
                    }
                    continue;
                }
            }
            lines.push(line.to_string());
        }
        if let Some(key) = new_key {
            if !known.is_empty() && !wrote_known {
                lines.push(format!("{}={}", known[0], key));
            }
        }
        let mut out = lines.join("\n");
        if !out.is_empty() {
            out.push('\n');
        }
        write_text_atomic(&path, &out, Some(0o600))
            .map_err(|e| env_path_error(&path, e))?;
    }
    Ok(())
}
