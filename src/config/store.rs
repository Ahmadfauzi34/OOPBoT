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
    quarantine_corrupt_json, read_json_file, write_json_atomic, write_text_atomic,
};
use crate::common::system_dir::{machine_read_path, machine_write_path};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Nama field yang pembaca auth sendiri kenali sebagai kredensial
/// (lihat `extract_auth_credentials`) plus nama rahasia umum. Daftar
/// ini batas strip-nya: field bernama di luar daftar tidak dinilai.
const CREDENTIAL_FIELD_NAMES: &[&str] = &[
    "apiKey",
    "scannedApiKey",
    "token",
    "accessToken",
    "access_token",
    "access",
    "key",
    "refreshToken",
    "refresh_token",
    "secret",
    "clientSecret",
    "password",
    "authorization",
];

/// Buang field kredensial duplikat secara rekursif. auth.json
/// (0o600) satu-satunya sumber kunci provider; models/settings
/// tidak lagi menyimpan salinannya. Pengecualian: penanda keyless
/// `no-api-key` bukan kredensial dan dipertahankan.
pub(crate) fn strip_credential_fields(value: &mut Value) {
    match value {
        Value::Object(obj) => {
            obj.retain(|k, v| {
                !(CREDENTIAL_FIELD_NAMES.contains(&k.as_str())
                    && v.as_str() != Some("no-api-key"))
            });
            for v in obj.values_mut() {
                strip_credential_fields(v);
            }
        }
        Value::Array(items) => {
            for v in items {
                strip_credential_fields(v);
            }
        }
        _ => {}
    }
}

/// Sidik tak-bisa-dibalik (FNV-1a 64) untuk membandingkan kunci
/// hasil scan tanpa menyimpan kuncinya di models.json.
pub(crate) fn key_fingerprint(api_key: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in api_key.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{:016x}", hash)
}

/// Sebelum menulis berkas config: karantina salinan korup (jalur
/// baca maupun tulis) + receipt guard, supaya tulis berikutnya
/// tidak menimpa diam isi yang mungkin masih memuat kunci lain.
pub(crate) fn quarantine_corrupt_config(config_dir: &Path, name: &str) {
    let read_path = machine_read_path(config_dir, name);
    let write_path = machine_write_path(config_dir, name);
    let mut paths = vec![read_path];
    if write_path != paths[0] {
        paths.push(write_path);
    }
    for path in paths {
        if let Some(dest) = quarantine_corrupt_json(&path) {
            crate::common::guard_receipt::record(format!(
                "guard: config korup berkas={} karantina={}",
                name,
                dest.file_name().and_then(|n| n.to_str()).unwrap_or("conflicts")
            ));
        }
    }
}

/// Migrasi kunci legacy yang hanya ada di `providers.<id>.apiKey`
/// models.json ke auth.json (0o600) sebelum strip membuangnya —
/// tulis models tak terkait tidak boleh menghapus kredensial yang
/// sedang dipakai (fallback baca mengandalkannya) tanpa jejak.
/// Provider yang auth-nya sudah berisi tidak disentuh (auth menang);
/// `exclude` adalah provider yang entrinya sengaja diganti/dihapus
/// pemanggil (save/remove/local-sync), kuncinya tidak dihidupkan
/// lagi. Receipt guard per migrasi, tanpa nilai kunci. Gagal tulis
/// auth = Err, pemanggil wajib berhenti sebelum strip/tulis models.
pub(crate) fn migrate_legacy_models_keys(
    config_dir: &Path,
    models_json: &Value,
    exclude: Option<&str>,
) -> std::io::Result<()> {
    let Some(providers) = models_json.get("providers").and_then(|p| p.as_object()) else {
        return Ok(());
    };
    let legacy: Vec<(String, String)> = providers
        .iter()
        .filter(|(id, _)| Some(id.as_str()) != exclude)
        .filter_map(|(id, entry)| {
            let key = entry.get("apiKey")?.as_str()?.trim();
            if key.is_empty() || key == "no-api-key" {
                None
            } else {
                Some((id.clone(), key.to_string()))
            }
        })
        .collect();
    if legacy.is_empty() {
        return Ok(());
    }
    quarantine_corrupt_config(config_dir, "auth.json");
    let mut auth_json = read_json_file(&machine_read_path(config_dir, "auth.json"));
    if !auth_json.is_object() {
        auth_json = json!({});
    }
    let mut migrated: Vec<String> = Vec::new();
    for (id, key) in legacy {
        if extract_auth_credentials(&auth_json, &id).is_none() {
            auth_json[&id] = json!({ "type": "api_key", "apiKey": key });
            migrated.push(id);
        }
    }
    if migrated.is_empty() {
        return Ok(());
    }
    write_json_atomic(
        &machine_write_path(config_dir, "auth.json"),
        &auth_json,
        Some(0o600),
    )?;
    for id in migrated {
        crate::common::guard_receipt::record(format!(
            "guard: kredensial legacy provider={} migrasi=models->auth",
            id
        ));
    }
    Ok(())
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

/// Simpan API key provider ke `auth.json` secara atomik dengan permission `0o600`.
/// Bila `base_url` diberikan (dan tidak kosong), perbarui pula entri `models.json`.
pub(crate) fn save_auth_key(
    config_dir: &Path,
    provider_id: &str,
    api_key: &str,
    base_url: Option<&str>,
) -> std::io::Result<()> {
    quarantine_corrupt_config(config_dir, "auth.json");
    let auth_path = machine_write_path(config_dir, "auth.json");
    let mut auth_json = read_json_file(&machine_read_path(config_dir, "auth.json"));
    if !auth_json.is_object() {
        auth_json = json!({});
    }
    auth_json[provider_id] = json!({
        "type": "api_key",
        "apiKey": api_key,
    });
    write_json_atomic(&auth_path, &auth_json, Some(0o600))?;

    if let Some(url) = base_url.filter(|u| !u.is_empty()) {
        quarantine_corrupt_config(config_dir, "models.json");
        let models_path = machine_write_path(config_dir, "models.json");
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
        models_json["providers"][provider_id]["baseUrl"] = json!(url);
        // Kunci hanya di auth.json; salinan legacy provider lain
        // dimigrasi dulu, baru dibersihkan pada tulis ini juga.
        migrate_legacy_models_keys(config_dir, &models_json, Some(provider_id))?;
        strip_credential_fields(&mut models_json);
        write_json_atomic(&models_path, &models_json, Some(0o600))?;
    }
    Ok(())
}

/// Hapus kredensial `provider_id` dari `auth.json` dan tulis ulang secara atomik dengan mode `0o600`.
pub(crate) fn remove_auth_key(config_dir: &Path, provider_id: &str) -> std::io::Result<()> {
    quarantine_corrupt_config(config_dir, "auth.json");
    let auth_path = machine_write_path(config_dir, "auth.json");
    let mut auth_json = read_json_file(&machine_read_path(config_dir, "auth.json"));
    if let Some(obj) = auth_json.as_object_mut() {
        obj.remove(provider_id);
        write_json_atomic(&auth_path, &auth_json, Some(0o600))?;
    }
    Ok(())
}

/// Perbarui default provider, model, dan thinking level di `settings.json` secara atomik.
pub(crate) fn save_settings_defaults(
    config_dir: &Path,
    default_provider: Option<&str>,
    default_model: Option<&str>,
    default_thinking_level: Option<&str>,
) -> std::io::Result<()> {
    quarantine_corrupt_config(config_dir, "settings.json");
    let settings_path = machine_write_path(config_dir, "settings.json");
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
    write_json_atomic(&settings_path, &settings, Some(0o600))
}

/// Simpan daftar model hasil scan `/models` untuk `provider_id` ke `models.json`.
pub(crate) fn save_scanned_models(
    config_dir: &Path,
    provider_id: &str,
    scanned: &[ModelInfo],
    api_key: &str,
) -> std::io::Result<()> {
    if scanned.is_empty() {
        return Ok(());
    }
    quarantine_corrupt_config(config_dir, "models.json");
    let models_path = machine_write_path(config_dir, "models.json");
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
    if !api_key.is_empty() {
        models_json["providers"][provider_id]["scannedKeyFingerprint"] =
            json!(key_fingerprint(api_key));
    }
    migrate_legacy_models_keys(config_dir, &models_json, None)?;
    strip_credential_fields(&mut models_json);
    write_json_atomic(&models_path, &models_json, Some(0o600))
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
    quarantine_corrupt_config(config_dir, "models.json");
    let models_path = machine_write_path(config_dir, "models.json");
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
    migrate_legacy_models_keys(config_dir, &models_json, None)?;
    strip_credential_fields(&mut models_json);
    write_json_atomic(&models_path, &models_json, Some(0o600))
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
