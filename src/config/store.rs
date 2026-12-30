//! Single source of truth untuk baca/tulis berkas konfigurasi & kredensial:
//! - `system/auth.json` (selalu ditulis secara atomik dengan permission Unix `0o600`)
//! - `system/models.json` (daftar model hasil scan, `baseUrl`, dan `modelOverrides`)
//! - `system/settings.json` (`defaultProvider`, `defaultModel`, `defaultThinkingLevel`)
//! - `~/.config/oopbot/.env` (token pengguna untuk CLI/REPL)
//!
//! Baca memakai fallback root lama selama masa transisi migrasi
//! `system/` (lihat `common::system_dir`); tulis selalu ke `system/`.

use super::catalog::ModelInfo;
use crate::common::fs::{
    quarantine_corrupt_json, quarantine_file, read_json_file, sha256_hex, write_json_atomic,
    write_text_atomic,
};
use crate::common::system_dir::{machine_read_path, machine_write_path};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

mod credential_fields;
mod env_mirror;
mod legacy;

use credential_fields::{is_credential_field, sanitize_url_string};
pub(crate) use credential_fields::strip_credential_fields;
use env_mirror::with_env_mirror_synced;
use legacy::legacy_provider_key;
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


/// Ekstrak kredensial (`(token, "oauth" | "api_key")`) dari `auth.json` untuk provider tertentu.
pub fn extract_auth_credentials(
    auth_json: &Value,
    provider_id: &str,
) -> Option<(String, &'static str)> {
    let entry = auth_json.get(provider_id)?;
    if let Some(s) = entry
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "no-api-key")
    {
        return Some((s.to_string(), "api_key"));
    }

    let obj = entry.as_object()?;
    let declared_type = obj.get("type").and_then(|v| v.as_str()).unwrap_or_default();

    let oauth_candidates = [
        obj.get("access").and_then(|v| v.as_str()),
        obj.get("access_token").and_then(|v| v.as_str()),
        obj.get("accessToken").and_then(|v| v.as_str()),
        obj.get("auth")
            .and_then(|a| a.get("access"))
            .and_then(|v| v.as_str()),
        obj.get("auth")
            .and_then(|a| a.get("access_token"))
            .and_then(|v| v.as_str()),
        obj.get("auth")
            .and_then(|a| a.get("accessToken"))
            .and_then(|v| v.as_str()),
    ];
    let api_candidates = [
        obj.get("apiKey").and_then(|v| v.as_str()),
        obj.get("key").and_then(|v| v.as_str()),
        obj.get("auth")
            .and_then(|a| a.get("apiKey"))
            .and_then(|v| v.as_str()),
        obj.get("auth")
            .and_then(|a| a.get("key"))
            .and_then(|v| v.as_str()),
    ];
    let token_fallback = obj.get("token").and_then(|v| v.as_str()).or_else(|| {
        obj.get("auth")
            .and_then(|a| a.get("token"))
            .and_then(|v| v.as_str())
    });

    if declared_type == "oauth" {
        if let Some(tok) = oauth_candidates
            .into_iter()
            .flatten()
            .chain(token_fallback)
            .map(str::trim)
            .find(|s| !s.is_empty() && *s != "no-api-key")
        {
            return Some((tok.to_string(), "oauth"));
        }
    }

    if let Some(key) = api_candidates
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty() && *s != "no-api-key")
    {
        return Some((key.to_string(), "api_key"));
    }

    if let Some(tok) = oauth_candidates
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty() && *s != "no-api-key")
    {
        return Some((tok.to_string(), "oauth"));
    }

    if let Some(tok) = token_fallback
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "no-api-key")
    {
        let kind = if declared_type == "oauth" {
            "oauth"
        } else {
            "api_key"
        };
        return Some((tok.to_string(), kind));
    }

    None
}

fn legacy_provider_old_key(config_dir: &Path, provider_id: &str) -> Option<String> {
    for models_path in [
        config_dir.join("system/models.json"),
        config_dir.join("models.json"),
    ] {
        let models_json = read_json_file(&models_path);
        if let Some((key, _)) = legacy_provider_key(&models_json["providers"][provider_id]) {
            return Some(key);
        }
    }
    let root_auth = read_json_file(&config_dir.join("auth.json"));
    extract_auth_credentials(&root_auth, provider_id).map(|(k, _)| k)
}

/// Buang salinan kredensial satu provider dari models root+system
/// dan auth root basi. Dipakai logout/remove/rotasi supaya kunci
/// lama tidak bangkit dari salinan mana pun.
fn purge_provider_model_copies(config_dir: &Path, provider_id: &str) -> std::io::Result<()> {
    for models_path in [
        config_dir.join("models.json"),
        config_dir.join("system/models.json"),
    ] {
        if !models_path.is_file() {
            continue;
        }
        // Models korup wajib karantina dulu, bukan dibaca {}
        // lalu ditimpa (kunci provider lain hilang senyap).
        if let Some(dest) = quarantine_corrupt_json(&models_path)? {
            crate::common::guard_receipt::record(format!(
                "guard: config korup berkas=models.json karantina={}",
                dest.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("conflicts")
            ));
            continue;
        }
        let mut models_json = read_json_file(&models_path);
        let before = models_json.clone();
        if let Some(entry) = models_json["providers"].get_mut(provider_id) {
            strip_credential_fields(entry);
        }
        if models_json != before {
            write_json_atomic(&models_path, &models_json, Some(0o600))?;
        }
    }
    Ok(())
}

/// Buang entri provider dari auth root basi sesudah auth
/// system tertulis (system menang; root tidak boleh bangkit).
fn purge_provider_root_auth(config_dir: &Path, provider_id: &str) -> std::io::Result<()> {
    let root_auth = config_dir.join("auth.json");
    let system_auth = config_dir.join("system/auth.json");
    if root_auth.is_file() && system_auth.is_file() {
        if let Some(dest) = quarantine_corrupt_json(&root_auth)? {
            crate::common::guard_receipt::record(format!(
                "guard: config korup berkas=auth.json karantina={}",
                dest.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("conflicts")
            ));
        } else {
        let mut root_json = read_json_file(&root_auth);
        if let Some(obj) = root_json.as_object_mut() {
            if obj.remove(provider_id).is_some() {
                write_json_atomic(&root_auth, &root_json, Some(0o600))?;
            }
        }
        }
    }
    Ok(())
}

/// Simpan API key provider ke `auth.json` atomik 0o600, sinkronkan
/// cermin `.env`, buang salinan legacy provider ini. Kunci kosong
/// atau `no-api-key` berarti hapus kredensial (logout), bukan
/// membiarkan kunci lama hidup. Bila `base_url` diberikan,
/// perbarui pula entri `models.json` lewat ritual bersama.
pub(crate) fn save_auth_key(
    config_dir: &Path,
    provider_id: &str,
    api_key: &str,
    base_url: Option<&str>,
) -> std::io::Result<()> {
    let key = api_key.trim();
    if key.is_empty() || key == "no-api-key" {
        remove_auth_key(config_dir, provider_id)?;
    } else {
        quarantine_corrupt_config(config_dir, "auth.json")?;
        let mut auth_json = read_json_file(&machine_read_path(config_dir, "auth.json"));
        if !auth_json.is_object() {
            auth_json = json!({});
        }
        let old_key = extract_auth_credentials(&auth_json, provider_id)
            .map(|(k, _)| k)
            .or_else(|| legacy_provider_old_key(config_dir, provider_id));
        // Rotasi mengganti seluruh kredensial lama (termasuk
        // refresh/access OAuth), hanya sidik scan yang dipertahankan.
        let mut entry = serde_json::Map::new();
        if let Some(fp) = auth_json[provider_id]["scannedKeyFingerprint"].clone().as_str() {
            entry.insert("scannedKeyFingerprint".to_string(), json!(fp));
        }
        entry.insert("type".to_string(), json!("api_key"));
        entry.insert("apiKey".to_string(), json!(key));
        auth_json[provider_id] = Value::Object(entry);
        with_env_mirror_synced(
            config_dir,
            provider_id,
            old_key.as_deref(),
            Some(key),
            || {
                // Purge models dulu, baru auth, terakhir auth
                // root: gagal sebelum auth tertulis me-rollback
                // cermin; gagal sesudahnya tidak (committed).
                purge_provider_model_copies(config_dir, provider_id)
                    .map_err(|e| (false, e))?;
                write_json_atomic(
                    &machine_write_path(config_dir, "auth.json"),
                    &auth_json,
                    Some(0o600),
                )
                .map_err(|e| (false, e))?;
                purge_provider_root_auth(config_dir, provider_id)
                    .map_err(|e| (true, e))
            },
        )?;
    }

    if let Some(url) = base_url.filter(|u| !u.is_empty()) {
        quarantine_corrupt_config(config_dir, "models.json")?;
        let mut models_json = read_json_file(&machine_read_path(config_dir, "models.json"));
        if !models_json.is_object() {
            models_json = json!({ "providers": {} });
        }
        if !models_json["providers"].is_object() {
            models_json["providers"] = json!({});
        }
        if !models_json["providers"][provider_id].is_object() {
            models_json["providers"][provider_id] = json!({});
        }
        models_json["providers"][provider_id]["baseUrl"] = json!(sanitize_url_string(url));
        write_models_json(config_dir, &mut models_json, Some(provider_id))?;
    }
    Ok(())
}

/// Logout/remove tuntas: entri auth dihapus (berkas system tetap
/// ditulis sebagai penanda supaya fallback root tidak bangkit),
/// salinan legacy models/root dibuang, cermin `.env` dihapus.
pub(crate) fn remove_auth_key(config_dir: &Path, provider_id: &str) -> std::io::Result<()> {
    quarantine_corrupt_config(config_dir, "auth.json")?;
    let mut auth_json = read_json_file(&machine_read_path(config_dir, "auth.json"));
    if !auth_json.is_object() {
        auth_json = json!({});
    }
    let old_key = extract_auth_credentials(&auth_json, provider_id)
        .map(|(k, _)| k)
        .or_else(|| legacy_provider_old_key(config_dir, provider_id));
    if let Some(obj) = auth_json.as_object_mut() {
        obj.remove(provider_id);
    }
    with_env_mirror_synced(config_dir, provider_id, old_key.as_deref(), None, || {
        // Urutan sama dengan save_auth_key (re-audit delta5 M3).
        purge_provider_model_copies(config_dir, provider_id).map_err(|e| (false, e))?;
        write_json_atomic(
            &machine_write_path(config_dir, "auth.json"),
            &auth_json,
            Some(0o600),
        )
        .map_err(|e| (false, e))?;
        purge_provider_root_auth(config_dir, provider_id).map_err(|e| (true, e))
    })
}

/// Perbarui default provider, model, dan thinking level di `settings.json` secara atomik.
pub(crate) fn save_settings_defaults(
    config_dir: &Path,
    default_provider: Option<&str>,
    default_model: Option<&str>,
    default_thinking_level: Option<&str>,
) -> std::io::Result<()> {
    quarantine_corrupt_config(config_dir, "settings.json")?;
    let mut settings = read_json_file(&machine_read_path(config_dir, "settings.json"));
    if !settings.is_object() {
        settings = json!({});
    }
    if let Some(p) = default_provider {
        settings["defaultProvider"] = json!(p);
    }
    if let Some(m) = default_model {
        settings["defaultModel"] = json!(m);
    }
    if let Some(l) = default_thinking_level {
        settings["defaultThinkingLevel"] = json!(l);
    }
    write_settings_json(config_dir, &settings)
}

/// Simpan daftar model hasil scan `/models`. Sidik kunci scan
/// tinggal di auth.json 0o600, tidak di models.json.
pub(crate) fn save_scanned_models(
    config_dir: &Path,
    provider_id: &str,
    scanned: &[ModelInfo],
    api_key: &str,
) -> std::io::Result<()> {
    if scanned.is_empty() {
        return Ok(());
    }
    if !api_key.trim().is_empty() {
        quarantine_corrupt_config(config_dir, "auth.json")?;
        let mut auth_json = read_json_file(&machine_read_path(config_dir, "auth.json"));
        if !auth_json.is_object() {
            auth_json = json!({});
        }
        if !auth_json[provider_id].is_object() {
            let existing = auth_json[provider_id].clone();
            auth_json[provider_id] = if existing.as_str().is_some_and(|s| !s.trim().is_empty()) {
                json!({ "type": "api_key", "apiKey": existing })
            } else {
                json!({})
            };
        }
        auth_json[provider_id]["scannedKeyFingerprint"] = json!(key_fingerprint(api_key.trim()));
        write_json_atomic(
            &machine_write_path(config_dir, "auth.json"),
            &auth_json,
            Some(0o600),
        )?;
    }
    quarantine_corrupt_config(config_dir, "models.json")?;
    let mut models_json = read_json_file(&machine_read_path(config_dir, "models.json"));
    if !models_json.is_object() {
        models_json = json!({ "providers": {} });
    }
    if !models_json["providers"].is_object() {
        models_json["providers"] = json!({});
    }
    if !models_json["providers"][provider_id].is_object() {
        models_json["providers"][provider_id] = json!({});
    }
    let serialized: Vec<Value> = scanned
        .iter()
        .map(|m| m.to_oopbot_json(Some(provider_id)))
        .collect();
    models_json["providers"][provider_id]["models"] = json!(serialized);
    write_models_json(config_dir, &mut models_json, None)
}

/// Simpan patch override properti model tertentu ke `models.json`.
pub(crate) fn save_model_override(
    config_dir: &Path,
    provider_id: &str,
    model_id: &str,
    override_patch: &Value,
) -> std::io::Result<()> {
    let Some(patch_obj) = override_patch.as_object() else {
        return Ok(());
    };
    quarantine_corrupt_config(config_dir, "models.json")?;
    let mut models_json = read_json_file(&machine_read_path(config_dir, "models.json"));
    if !models_json.is_object() {
        models_json = json!({ "providers": {} });
    }
    if !models_json["providers"].is_object() {
        models_json["providers"] = json!({});
    }
    if !models_json["providers"][provider_id].is_object() {
        models_json["providers"][provider_id] = json!({});
    }
    if !models_json["providers"][provider_id]["modelOverrides"].is_object() {
        models_json["providers"][provider_id]["modelOverrides"] = json!({});
    }
    if !models_json["providers"][provider_id]["modelOverrides"][model_id].is_object() {
        models_json["providers"][provider_id]["modelOverrides"][model_id] = json!({});
    }
    for (k, v) in patch_obj {
        models_json["providers"][provider_id]["modelOverrides"][model_id][k] = v.clone();
    }
    write_models_json(config_dir, &mut models_json, None)
}

/// Baca pasangan `KEY=VALUE` dari `~/.config/oopbot/.env`.
pub(crate) fn read_user_env_map() -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(home) = std::env::var("HOME") else {
        return map;
    };
    let Ok(content) = std::fs::read_to_string(PathBuf::from(home).join(".config/oopbot/.env"))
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
    let Ok(home) = std::env::var("HOME") else {
        return;
    };
    let env_path = PathBuf::from(home).join(".config/oopbot/.env");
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
