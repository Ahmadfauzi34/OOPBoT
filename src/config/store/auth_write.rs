//! Tulis auth (Fase B langkah auth PR kedua C3): simpan/hapus
//! kunci provider, default settings, model hasil scan, dan
//! override model. Baca/purge di auth_read.rs — satu auth.rs
//! akhir 377 baris Red, wajib dua berkas (koreksi C3). Debt
//! logout variabel `.env` kustom: nama variabel cermin dicatat
//! di entri auth (`envMirrorVars`) supaya rotasi/logout ikut
//! membersihkannya, digerbang nilai == kunci lama di
//! env_mirror.

use super::env_mirror::{env_vars_holding_key, is_env_var_name};
use super::{
    extract_auth_credentials, key_fingerprint, legacy_provider_old_key,
    purge_provider_model_copies, purge_provider_root_auth, quarantine_corrupt_config,
    sanitize_url_string, user_home, with_env_mirror_synced, write_models_json,
    write_settings_json,
};
use crate::common::fs::{read_json_file, write_json_atomic};
use crate::common::system_dir::{machine_read_path, machine_write_path};
use crate::config::catalog::ModelInfo;
use serde_json::{json, Value};
use std::path::Path;

/// Variabel `.env` kustom tercatat di entri auth provider ini
/// (`envMirrorVars`, hanya nama — bukan rahasia). Entri lama
/// tanpa catatan = daftar kosong; logout tetap memindai kunci
/// lama (kandidat formal #65), jadi salinan kustom entri lama
/// ikut terhapus. Nama aneh dari auth.json suntingan tangan
/// disaring bentuk nama lingkungan biasa.
fn recorded_env_vars(auth_json: &Value, provider_id: &str) -> Vec<String> {
    let mut vars: Vec<String> = Vec::new();
    if let Some(list) = auth_json[provider_id]["envMirrorVars"].as_array() {
        for name in list.iter().filter_map(Value::as_str) {
            if is_env_var_name(name) && !vars.iter().any(|v| v == name) {
                vars.push(name.to_string());
            }
        }
    }
    vars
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
    // HOME resolved once per operation.
    let home = user_home();
    save_auth_key_with_home(config_dir, home.as_deref(), provider_id, api_key, base_url)
}

pub(crate) fn save_auth_key_with_home(
    config_dir: &Path,
    home: Option<&Path>,
    provider_id: &str,
    api_key: &str,
    base_url: Option<&str>,
) -> std::io::Result<()> {
    let key = api_key.trim();
    if key.is_empty() || key == "no-api-key" {
        remove_auth_key_with_home(config_dir, home, provider_id)?;
    } else {
        quarantine_corrupt_config(config_dir, "auth.json")?;
        let mut auth_json = read_json_file(&machine_read_path(config_dir, "auth.json"));
        if !auth_json.is_object() {
            auth_json = json!({});
        }
        let old_key = extract_auth_credentials(&auth_json, provider_id)
            .map(|(k, _)| k)
            .or_else(|| legacy_provider_old_key(config_dir, provider_id));
        // Variabel .env kustom cermin kunci ini: catatan lama
        // dipertahankan lintas rotasi, digabung pindai berkas
        // cermin untuk kunci lama (cermin ditambah sesudah save
        // sebelumnya / entri lama tanpa catatan) dan kunci baru
        // (cermin sudah memuat kunci yang baru disimpan).
        let mut recorded_vars = recorded_env_vars(&auth_json, provider_id);
        for found in old_key
            .as_deref()
            .map(|old| env_vars_holding_key(config_dir, home, old))
            .unwrap_or_default()
            .into_iter()
            .chain(env_vars_holding_key(config_dir, home, key))
        {
            if !recorded_vars.contains(&found) {
                recorded_vars.push(found);
            }
        }
        // Rotasi mengganti seluruh kredensial lama (termasuk
        // refresh/access OAuth), hanya sidik scan dan catatan
        // variabel cermin yang dipertahankan.
        let mut entry = serde_json::Map::new();
        if let Some(fp) = auth_json[provider_id]["scannedKeyFingerprint"].clone().as_str() {
            entry.insert("scannedKeyFingerprint".to_string(), json!(fp));
        }
        if !recorded_vars.is_empty() {
            entry.insert("envMirrorVars".to_string(), json!(recorded_vars));
        }
        entry.insert("type".to_string(), json!("api_key"));
        entry.insert("apiKey".to_string(), json!(key));
        auth_json[provider_id] = Value::Object(entry);
        with_env_mirror_synced(
            config_dir,
            home,
            provider_id,
            old_key.as_deref(),
            Some(key),
            &recorded_vars,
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
    let home = user_home();
    remove_auth_key_with_home(config_dir, home.as_deref(), provider_id)
}

pub(crate) fn remove_auth_key_with_home(
    config_dir: &Path,
    home: Option<&Path>,
    provider_id: &str,
) -> std::io::Result<()> {
    quarantine_corrupt_config(config_dir, "auth.json")?;
    let mut auth_json = read_json_file(&machine_read_path(config_dir, "auth.json"));
    if !auth_json.is_object() {
        auth_json = json!({});
    }
    let old_key = extract_auth_credentials(&auth_json, provider_id)
        .map(|(k, _)| k)
        .or_else(|| legacy_provider_old_key(config_dir, provider_id));
    // Catatan variabel cermin dibaca sebelum entri dihapus,
    // digabung pindai kunci lama: variabel kustom yang ditambah
    // sesudah save terakhir (atau entri lama tanpa catatan)
    // belum tercatat, logout langsung tidak boleh
    // meninggalkannya hidup (kandidat formal #65). Gerbang
    // nilai == kunci lama di sinkron tetap menjaga variabel
    // yang nilainya sudah diganti pengguna.
    let mut recorded_vars = recorded_env_vars(&auth_json, provider_id);
    if let Some(old) = old_key.as_deref() {
        for found in env_vars_holding_key(config_dir, home, old) {
            if !recorded_vars.contains(&found) {
                recorded_vars.push(found);
            }
        }
    }
    if let Some(obj) = auth_json.as_object_mut() {
        obj.remove(provider_id);
    }
    with_env_mirror_synced(
        config_dir,
        home,
        provider_id,
        old_key.as_deref(),
        None,
        &recorded_vars,
        || {
            // Urutan sama dengan save_auth_key (re-audit delta5 M3).
            purge_provider_model_copies(config_dir, provider_id).map_err(|e| (false, e))?;
            write_json_atomic(
                &machine_write_path(config_dir, "auth.json"),
                &auth_json,
                Some(0o600),
            )
            .map_err(|e| (false, e))?;
            purge_provider_root_auth(config_dir, provider_id).map_err(|e| (true, e))
        },
    )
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
