//! Baca + purge kredensial auth (Fase B langkah auth PR
//! pertama C3): ekstrak kredensial auth.json, kunci lama
//! legacy, buang salinan provider dari models/auth root.
//! Pindahan apa adanya dari store.rs tanpa perubahan
//! perilaku; tulis auth (simpan/hapus/scan/override) PR
//! berikutnya ke auth_write.rs — satu auth.rs akhir 377
//! baris Red, wajib dua berkas (koreksi C3).

use super::legacy::legacy_provider_key;
use super::strip_credential_fields;
use crate::common::fs::{quarantine_corrupt_json, read_json_file, write_json_atomic};
use serde_json::Value;
use std::path::Path;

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

pub(super) fn legacy_provider_old_key(config_dir: &Path, provider_id: &str) -> Option<String> {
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
pub(super) fn purge_provider_model_copies(config_dir: &Path, provider_id: &str) -> std::io::Result<()> {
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
pub(super) fn purge_provider_root_auth(config_dir: &Path, provider_id: &str) -> std::io::Result<()> {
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
