//! Seam cermin `.env` (Fase B seam pertama, C3): variabel
//! provider, snapshot/rollback, dan sinkron cermin 0o600.
//! Pindahan apa adanya dari store.rs tanpa perubahan perilaku;
//! debt logout variabel kustom + rollback menyebut path PR
//! terpisah. `env_vars_for_provider` katalog provider ikut
//! karena hanya dipakai sinkron — utang kohesi tercatat.

use crate::common::fs::write_text_atomic;
use std::path::{Path, PathBuf};

/// Variabel `.env` cermin satu provider dikenal. `.env` adalah
/// cermin tersinkron 0o600 untuk CLI lean, bukan sumber kedua
/// yang tertinggal: rotasi memperbaruinya, logout menghapusnya.
fn env_vars_for_provider(provider_id: &str) -> &'static [&'static str] {
    match provider_id {
        "google" => &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
        "anthropic" => &["ANTHROPIC_API_KEY"],
        "openai" | "openai-codex" => &["OPENAI_API_KEY"],
        "openrouter" => &["OPENROUTER_API_KEY"],
        "zai" => &["ZAI_API_KEY"],
        "kimi" | "kimi-coding" => &["KIMI_API_KEY"],
        "deepseek" => &["DEEPSEEK_API_KEY"],
        _ => &[],
    }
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

/// Sinkronkan cermin `.env`: `Some(key)` menulis variabel
/// provider dikenal (hanya berkas yang sudah ada), `None`
/// menghapusnya. Provider kustom hanya menyentuh
/// `OOPBOT_API_KEY` bila nilainya sama dengan kunci lama —
/// variabel itu bisa milik provider lain.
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

fn env_mirror_restore(snapshot: &[(PathBuf, bool, Option<String>)]) {
    for (path, existed, content) in snapshot {
        match content {
            Some(text) => {
                let _ = write_text_atomic(path, text, Some(0o600));
            }
            // Hanya hapus yang memang tidak ada saat snapshot;
            // berkas ada tapi tak terbaca tidak boleh dihapus
            // rollback.
            None if !existed => {
                let _ = std::fs::remove_file(path);
            }
            None => {}
        }
    }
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
    // Err((committed, e)): committed=true berarti auth otoritatif
    // sudah tertulis — cermin .env yang sudah sinkron TIDAK
    // di-rollback ke kunci lama (re-audit delta5 M3: auth/cermin
    // berpisah dan retry provider kustom tidak menyembuhkannya).
    step: impl FnOnce() -> Result<T, (bool, std::io::Error)>,
) -> std::io::Result<T> {
    let snapshot = env_mirror_snapshot(config_dir);
    if let Err(e) = sync_env_mirror(config_dir, provider_id, old_key, new_key) {
        env_mirror_restore(&snapshot);
        return Err(e);
    }
    match step() {
        Ok(v) => Ok(v),
        Err((true, e)) => Err(e),
        Err((false, e)) => {
            env_mirror_restore(&snapshot);
            Err(e)
        }
    }
}

fn sync_env_mirror(
    config_dir: &Path,
    provider_id: &str,
    old_key: Option<&str>,
    new_key: Option<&str>,
) -> std::io::Result<()> {
    let known = env_vars_for_provider(provider_id);
    for path in env_file_paths(config_dir) {
        if !path.exists() {
            continue;
        }
        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e),
        };
        let mut lines: Vec<String> = Vec::new();
        let mut wrote_known = false;
        for line in content.lines() {
            let trimmed = line.trim();
            let var = trimmed
                .split_once('=')
                .map(|(k, _)| k.trim().trim_start_matches("export ").trim());
            let value = trimmed
                .split_once('=')
                .map(|(_, v)| v.trim().trim_matches('"').trim_matches('\''));
            if let Some(var) = var {
                if known.contains(&var) {
                    if let Some(key) = new_key {
                        if !wrote_known {
                            lines.push(format!("{}={}", known[0], key));
                            wrote_known = true;
                        }
                    }
                    continue;
                }
                if var == "OOPBOT_API_KEY" && old_key.is_some() && value == old_key {
                    if let Some(key) = new_key {
                        lines.push(format!("OOPBOT_API_KEY={}", key));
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
        write_text_atomic(&path, &out, Some(0o600))?;
    }
    Ok(())
}
