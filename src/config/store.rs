//! Single source of truth untuk baca/tulis berkas konfigurasi & kredensial:
//! - `system/auth.json` (selalu ditulis secara atomik dengan permission Unix `0o600`)
//! - `system/models.json` (daftar model hasil scan, `baseUrl`, dan `modelOverrides`)
//! - `system/settings.json` (`defaultProvider`, `defaultModel`, `defaultThinkingLevel`)
//! - `~/.config/oopbot/.env` (token pengguna untuk CLI/REPL)
//!
//! Baca memakai fallback root lama selama masa transisi migrasi
//! `system/` (lihat `common::system_dir`); tulis selalu ke `system/`.

use crate::common::fs::{
    quarantine_corrupt_json, quarantine_file, read_json_file, sha256_hex, write_json_atomic,
    write_text_atomic,
};
use crate::common::system_dir::{machine_read_path, machine_write_path};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

mod auth_read;
mod auth_write;
mod credential_fields;
mod env_mirror;
mod legacy;

use credential_fields::{
    is_credential_field as canonical_credential_field, is_strip_only_credential_field,
    sanitize_url_string,
};
pub(crate) use credential_fields::strip_credential_fields;

/// Kanonik klasifikasi field kredensial untuk pemanggil di
/// luar store (hold staging): delegasi, bukan salinan pola.
pub(crate) fn is_credential_field(name: &str) -> bool {
    canonical_credential_field(name)
}

use auth_read::{legacy_provider_old_key, purge_provider_model_copies, purge_provider_root_auth};
pub use auth_read::extract_auth_credentials;
pub(crate) use auth_write::{
    remove_auth_key, remove_auth_key_with_home, save_auth_key, save_auth_key_with_home,
    save_model_override, save_scanned_models, save_settings_defaults,
};
use env_mirror::with_env_mirror_synced;
pub(crate) use legacy::{
    cleanup_legacy_credential_copies, cleanup_legacy_credential_copies_best_effort,
    migrate_legacy_models_keys,
};

/// Sidik SHA-256 kunci hasil scan. Hanya disimpan di auth.json
/// (0o600, di samping kuncinya sendiri) — models.json tidak lagi
/// membawa sidik apa pun, jadi tidak ada oracle offline untuk
/// menebak kunci lemah dari berkas yang ikut backup.
pub(crate) fn key_fingerprint(api_key: &str) -> String {
    sha256_hex(api_key.as_bytes())
}

/// Apakah kunci aktif sama dengan kunci saat scan terakhir.
/// Legacy `scannedApiKey` mentah hanya dibaca sampai tulis models
/// berikutnya membersihkannya; legacy kosong bukan bukti scan.
pub(crate) fn scanned_key_matches(config_dir: &Path, provider_id: &str, api_key: &str) -> bool {
    if api_key.trim().is_empty() {
        return false;
    }
    let auth_json = read_json_file(&machine_read_path(config_dir, "auth.json"));
    if let Some(fp) = auth_json[provider_id]["scannedKeyFingerprint"].as_str() {
        if fp == key_fingerprint(api_key) {
            return true;
        }
    }
    let models_json = read_json_file(&machine_read_path(config_dir, "models.json"));
    let legacy = models_json["providers"][provider_id]["scannedApiKey"]
        .as_str()
        .unwrap_or("")
        .trim();
    !legacy.is_empty() && legacy == api_key.trim()
}

/// Sebelum menulis berkas config: karantina salinan korup +
/// receipt guard. Kegagalan karantina = Err dan pemanggil
/// berhenti sebelum tulis (berkas asli utuh; perbaiki sebabnya
/// lalu ulangi). Bila salinan `system/` korup dikarantina,
/// salinan root basi ikut dikarantina supaya kunci lama yang
/// sudah dirotasi/dihapus tidak bangkit lewat fallback root.
pub(crate) fn quarantine_corrupt_config(config_dir: &Path, name: &str) -> std::io::Result<()> {
    let read_path = machine_read_path(config_dir, name);
    let write_path = machine_write_path(config_dir, name);
    let root_path = config_dir.join(name);
    let mut paths = vec![read_path];
    if write_path != paths[0] {
        paths.push(write_path.clone());
    }
    let mut quarantined_system = false;
    for path in paths {
        if let Some(dest) = quarantine_corrupt_json(&path)? {
            if path == write_path && write_path != root_path {
                quarantined_system = true;
            }
            crate::common::guard_receipt::record(format!(
                "guard: config korup berkas={} karantina={}",
                name,
                dest.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("conflicts")
            ));
        }
    }
    if quarantined_system && root_path.symlink_metadata().is_ok() {
        // Salinan root di samping system/ tidak pernah otoritatif;
        // sesudah system/ dikarantina ia akan terbaca fallback.
        // Karantina juga (byte-identik, receipt) — bukan dihapus.
        let dest = quarantine_file(
            &root_path,
            "stale-root",
            Some(&config_dir.join("system/conflicts")),
        )?;
        crate::common::guard_receipt::record(format!(
            "guard: config root basi berkas={} karantina={}",
            name,
            dest.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("conflicts")
        ));
    }
    Ok(())
}

/// Satu ritual tulis models.json untuk semua penulis: migrasi
/// legacy dulu (kecuali provider yang sengaja diganti/dihapus
/// pemanggil dan sudah ditangani auth-nya lebih dulu), strip,
/// karantina korup, tulis atomik 0o600. Urutan tidak lagi
/// disalin tujuh kali dengan variasi.
pub(crate) fn write_models_json(
    config_dir: &Path,
    models_json: &mut Value,
    exclude: Option<&str>,
) -> std::io::Result<()> {
    migrate_legacy_models_keys(config_dir, models_json, exclude)?;
    strip_credential_fields(models_json);
    quarantine_corrupt_config(config_dir, "models.json")?;
    write_json_atomic(
        &machine_write_path(config_dir, "models.json"),
        models_json,
        Some(0o600),
    )
}

/// Satu ritual tulis settings.json: karantina korup + atomik
/// 0o600. Field kunci pencarian web di settings hidup memang
/// disimpan di sini (0o600); yang wajib bersih adalah salinan
/// staged backup, bukan berkas hidupnya.
pub(crate) fn write_settings_json(config_dir: &Path, settings: &Value) -> std::io::Result<()> {
    quarantine_corrupt_config(config_dir, "settings.json")?;
    write_json_atomic(
        &machine_write_path(config_dir, "settings.json"),
        settings,
        Some(0o600),
    )
}




// Only HOME read in the store tree. Empty HOME stays
// Some(""): relative path behavior is pinned as-is.
pub(crate) fn user_home() -> Option<PathBuf> {
    home_from_var(std::env::var("HOME"))
}

// Pure mapping: unset/non-UTF8 -> None, empty stays.
fn home_from_var(var: Result<String, std::env::VarError>) -> Option<PathBuf> {
    var.ok().map(PathBuf::from)
}

#[cfg(test)]
mod home_tests {
    use super::home_from_var;
    use std::ffi::OsString;
    use std::path::PathBuf;

    #[test]
    fn home_from_var_cells() {
        assert_eq!(home_from_var(Ok("/home/u".into())), Some(PathBuf::from("/home/u")));
        assert_eq!(home_from_var(Ok(String::new())), Some(PathBuf::new()));
        assert_eq!(
            home_from_var(Err(std::env::VarError::NotPresent)),
            None
        );
        assert_eq!(
            home_from_var(Err(std::env::VarError::NotUnicode(OsString::from("x")))),
            None
        );
    }
}

pub(crate) fn read_user_env_map() -> HashMap<String, String> {
    read_user_env_map_with(user_home().as_deref())
}

fn read_user_env_map_with(home: Option<&Path>) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some(home) = home else {
        return map;
    };
    let Ok(content) = std::fs::read_to_string(home.join(".config/oopbot/.env"))
    else {
        return map;
    };
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim().to_string();
            let val = v
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .trim()
                .to_string();
            if !val.is_empty() {
                map.insert(key, val);
            }
        }
    }
    map
}

/// Simpan kredensial CLI/REPL aktif ke `~/.config/oopbot/.env` secara atomik dengan mode `0o600`.
pub(crate) fn save_token_to_user_env(api_key: &str, base_url: Option<&str>, model: &str) {
    save_token_to_user_env_with(user_home().as_deref(), api_key, base_url, model)
}

fn save_token_to_user_env_with(
    home: Option<&Path>,
    api_key: &str,
    base_url: Option<&str>,
    model: &str,
) {
    let Some(home) = home else {
        return;
    };
    let env_path = home.join(".config/oopbot/.env");
    let mut content = String::new();
    let key = api_key.trim();
    let url_lower = base_url.unwrap_or("").to_lowercase();

    if key.starts_with("sk-or-") || url_lower.contains("openrouter.ai") {
        content.push_str(&format!("OPENROUTER_API_KEY={}\n", key));
        if let Some(url) = base_url {
            content.push_str(&format!("OPENROUTER_BASE_URL={}\n", url));
        }
        content.push_str(&format!("OOPBOT_MODEL={}\n", model));
    } else if url_lower.contains("deepseek.com") {
        content.push_str(&format!("DEEPSEEK_API_KEY={}\n", key));
        if let Some(url) = base_url {
            content.push_str(&format!("DEEPSEEK_BASE_URL={}\n", url));
        }
        content.push_str(&format!("OOPBOT_MODEL={}\n", model));
    } else if url_lower.contains("anthropic.com") || key.starts_with("sk-ant-") {
        content.push_str(&format!("ANTHROPIC_API_KEY={}\n", key));
        if let Some(url) = base_url {
            content.push_str(&format!("ANTHROPIC_BASE_URL={}\n", url));
        }
        content.push_str(&format!("OOPBOT_MODEL={}\n", model));
    } else if url_lower.contains("openai.com") {
        content.push_str(&format!("OPENAI_API_KEY={}\n", key));
        if let Some(url) = base_url {
            content.push_str(&format!("OPENAI_BASE_URL={}\n", url));
        }
        content.push_str(&format!("OOPBOT_MODEL={}\n", model));
    } else if url_lower.contains("googleapis.com") || key.starts_with("AIzaSy") {
        content.push_str(&format!("GEMINI_API_KEY={}\nGEMINI_MODEL={}\n", key, model));
        if let Some(url) = base_url {
            content.push_str(&format!("GEMINI_BASE_URL={}\n", url));
        }
    } else {
        content.push_str(&format!("OOPBOT_API_KEY={}\n", key));
        if let Some(url) = base_url {
            content.push_str(&format!("OOPBOT_BASE_URL={}\n", url));
        }
        content.push_str(&format!("OOPBOT_MODEL={}\n", model));
    }
    let _ = write_text_atomic(&env_path, &content, Some(0o600));
}
