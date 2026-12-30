//! Migrasi + cleanup kredensial legacy (Fase B langkah 3 C3):
//! kunci models lama dimigrasi ke auth.json lalu salinannya
//! dibuang tunak. Pindahan apa adanya dari store.rs tanpa
//! perubahan perilaku; kernel bersama (extract_auth_credentials,
//! karantina, sidik) tetap di store, policy di credential_fields.

use super::{
    extract_auth_credentials, is_credential_field, key_fingerprint, quarantine_corrupt_config,
    strip_credential_fields,
};
use crate::common::fs::{quarantine_corrupt_json, read_json_file, write_json_atomic};
use crate::common::system_dir::{machine_read_path, machine_write_path};
use serde_json::{json, Value};
use std::path::Path;

pub(crate) fn cleanup_legacy_credential_copies_best_effort(config_dir: &Path) {
    if let Err(e) = cleanup_legacy_credential_copies(config_dir) {
        crate::common::guard_receipt::record(format!(
            "guard: kredensial legacy cleanup gagal sebab={}",
            e.kind()
        ));
    }
}

/// Kunci legacy satu entri provider models, semua bentuk yang
/// strip buang dan pembaca auth kenali (`apiKey`, `token`,
/// `access`, `auth.*`, `scannedApiKey` sebagai satu-satunya).
pub(super) fn legacy_provider_key(entry: &Value) -> Option<(String, &'static str)> {
    let wrapper = json!({ "p": entry });
    if let Some(found) = extract_auth_credentials(&wrapper, "p") {
        return Some(found);
    }
    // Bentuk strip-saja (formal #60, diperluas re-audit delta5):
    // migrasi menilai pola yang sama dengan strip — sufiks
    // eksplisit (`mySecretKey`/`myPassphrase`/`accessKey`), wadah
    // array (`credentials:[{apiKey}]`, `credentials:["k"]`) dan
    // bersarang dalam (`credentials.deep.apiKey`) — bukan daftar
    // nama persis yang lebih sempit, supaya kunci tidak hilang
    // senyap saat strip. BFS terbatas kedalaman: kandidat
    // terdangkal menang, nama apiKey/access/bearer didahulukan
    // dalam satu lapis; sidik scan tidak pernah jadi kunci.
    fn candidate_rank(normalized: &str) -> u8 {
        if normalized.ends_with("apikey") {
            0
        } else if normalized.ends_with("accesskey")
            || normalized.ends_with("accesskeyid")
            || normalized == "access"
            || normalized.ends_with("accesstoken")
            || normalized == "bearer"
        {
            1
        } else if normalized.ends_with("secretkey")
            || normalized.ends_with("passphrase")
            || normalized.ends_with("privatekey")
            || normalized.ends_with("encryptionkey")
            || normalized.ends_with("signingkey")
            || normalized.ends_with("sessionkey")
        {
            2
        } else if normalized == "scannedapikey" {
            9
        } else {
            5
        }
    }
    fn normalize(name: &str) -> String {
        name.chars()
            .filter(|c| *c != '_' && *c != '-')
            .flat_map(|c| c.to_lowercase())
            .collect()
    }
    fn usable(text: &str) -> Option<String> {
        let text = text.trim();
        if text.is_empty() || text == "no-api-key" {
            None
        } else {
            Some(text.to_string())
        }
    }
    // (nilai, kedalaman, parent-credential-untuk-array)
    let mut queue: Vec<(&Value, usize, bool)> = vec![(entry, 0, false)];
    let mut head = 0;
    while head < queue.len() {
        let depth = queue[head].1;
        // Semua simpul lapis ini dinilai dulu sebelum turun.
        let mut layer: Vec<(u8, String)> = Vec::new();
        let mut next: Vec<(&Value, usize, bool)> = Vec::new();
        while head < queue.len() && queue[head].1 == depth {
            let (value, _, parent_credential) = queue[head];
            head += 1;
            match value {
                Value::Object(obj) => {
                    for (k, v) in obj {
                        let normalized = normalize(k);
                        if normalized == "scannedkeyfingerprint" {
                            continue;
                        }
                        if is_credential_field(k) {
                            if let Some(text) = v.as_str().and_then(usable) {
                                layer.push((candidate_rank(&normalized), text));
                            }
                        }
                        if depth < 16 && (v.is_object() || v.is_array()) {
                            next.push((v, depth + 1, is_credential_field(k)));
                        }
                    }
                }
                Value::Array(items) => {
                    for item in items {
                        if parent_credential {
                            if let Some(text) = item.as_str().and_then(usable) {
                                layer.push((5, text));
                            }
                        }
                        if depth < 16 && (item.is_object() || item.is_array()) {
                            next.push((item, depth + 1, parent_credential));
                        }
                    }
                }
                _ => {}
            }
        }
        if !layer.is_empty() {
            layer.sort_by_key(|(rank, _)| *rank);
            return Some((layer.remove(0).1, "api_key"));
        }
        queue.extend(next);
    }
    let scanned = entry.get("scannedApiKey")?.as_str()?.trim();
    if scanned.is_empty() || scanned == "no-api-key" {
        None
    } else {
        Some((scanned.to_string(), "api_key"))
    }
}

/// Apakah nilai di bawah field kredensial benar-benar membawa
/// kredensial: string tak kosong, atau wadah (objek/array) yang
/// di dalamnya ada string kredensial/refresh tak kosong. Wadah
/// type-only/note-only (`{"auth":{"type":"oauth"}}`,
/// `{"credentials":{"note":"hi"}}`) bukan kredensial — menilai
/// objek tak kosong saja membuat kunci legacy hilang saat strip.
fn credential_value_present(value: &Value) -> bool {
    match value {
        Value::String(s) => !s.trim().is_empty() && s.trim() != "no-api-key",
        Value::Array(items) => items.iter().any(credential_value_present),
        Value::Object(obj) => obj.iter().any(|(k, v)| {
            k != "scannedKeyFingerprint" && is_credential_field(k) && credential_value_present(v)
        }),
        _ => false,
    }
}

/// Entri auth yang menghalangi migrasi legacy: hanya yang
/// berkredensial/refresh nyata (dinilai rekursif, wadah
/// bersarang termasuk), bukan entri type-only/note-only.
fn auth_entry_has_credential(entry: &Value) -> bool {
    match entry {
        Value::String(_) => credential_value_present(entry),
        Value::Object(obj) => obj.iter().any(|(k, v)| {
            k != "scannedKeyFingerprint" && is_credential_field(k) && credential_value_present(v)
        }),
        _ => false,
    }
}

/// Migrasi kunci legacy models.json ke auth.json (0o600) sebelum
/// strip membuangnya. Entri auth yang sudah ada tidak pernah
/// ditimpa — termasuk entri OAuth refresh-only yang
/// `extract_auth_credentials` tidak kenali sebagai kredensial
/// aktif. `exclude` = provider yang auth-nya pemanggil sudah
/// ganti/hapus lebih dulu. Gagal tulis auth = Err, berhenti
/// sebelum strip.
pub(crate) fn migrate_legacy_models_keys(
    config_dir: &Path,
    models_json: &Value,
    exclude: Option<&str>,
) -> std::io::Result<()> {
    let Some(providers) = models_json.get("providers").and_then(|p| p.as_object()) else {
        return Ok(());
    };
    let legacy: Vec<(String, String, &'static str)> = providers
        .iter()
        .filter(|(id, _)| Some(id.as_str()) != exclude)
        .filter_map(|(id, entry)| legacy_provider_key(entry).map(|(k, kind)| (id.clone(), k, kind)))
        .collect();
    if legacy.is_empty() {
        return Ok(());
    }
    // Bukti scan legacy ikut pindah sebagai sidik di auth sebelum
    // strip membuang scannedApiKey; tanpa ini cleanup start
    // memicu auto-scan ulang yang tidak perlu.
    let scanned: Vec<(String, String)> = providers
        .iter()
        .filter(|(id, _)| Some(id.as_str()) != exclude)
        .filter_map(|(id, entry)| {
            let key = entry.get("scannedApiKey")?.as_str()?.trim();
            if key.is_empty() || key == "no-api-key" {
                None
            } else {
                Some((id.clone(), key.to_string()))
            }
        })
        .collect();
    quarantine_corrupt_config(config_dir, "auth.json")?;
    let mut auth_json = read_json_file(&machine_read_path(config_dir, "auth.json"));
    if !auth_json.is_object() {
        auth_json = json!({});
    }
    let mut migrated: Vec<String> = Vec::new();
    for (id, key, kind) in legacy {
        let existing = auth_json.get(&id).cloned();
        // Hanya entri berkredensial/refresh nyata yang menghalangi
        // migrasi: entri type-only/note-only tanpa kunci tidak boleh
        // membuat kunci legacy hilang saat strip.
        let has_entry = existing.as_ref().is_some_and(auth_entry_has_credential);
        if !has_entry {
            let mut entry = existing
                .and_then(|e| e.as_object().cloned())
                .unwrap_or_default();
            entry.insert("type".to_string(), json!(kind));
            entry.insert(
                if kind == "oauth" { "access" } else { "apiKey" }.to_string(),
                json!(key),
            );
            auth_json[&id] = Value::Object(entry);
            migrated.push(id);
        } else {
            // Auth menang: salinan legacy dibuang strip, tapi
            // tidak senyap — receipt menyebut providernya saja.
            crate::common::guard_receipt::record(format!(
                "guard: kredensial legacy provider={} dibuang=auth-menang",
                id
            ));
        }
    }
    let mut fingerprint_added = false;
    for (id, scanned_key) in scanned {
        let auth_key = extract_auth_credentials(&auth_json, &id).map(|(k, _)| k);
        if auth_key.as_deref() == Some(scanned_key.as_str())
            && auth_json[&id]["scannedKeyFingerprint"].is_null()
        {
            if !auth_json[&id].is_object() {
                auth_json[&id] = json!({ "type": "api_key", "apiKey": scanned_key });
            }
            auth_json[&id]["scannedKeyFingerprint"] = json!(key_fingerprint(&scanned_key));
            fingerprint_added = true;
        }
    }
    if migrated.is_empty() && !fingerprint_added {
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

/// Bersihkan salinan legacy mentah keadaan tunak saat start:
/// kunci models dimigrasi ke auth lalu field-nya dibuang, bukan
/// menunggu tulis models tak terkait yang mungkin tak pernah
/// datang. Gagal = Err; pemanggil start mencatat receipt dan
/// lanjut (fallback baca auth-menang tetap aman).
pub(crate) fn cleanup_legacy_credential_copies(config_dir: &Path) -> std::io::Result<()> {
    // System dulu, root legacy sesudahnya: kunci system yang
    // termigrasi menghalangi salinan root basi menimpanya, dan
    // salinan root tetap dibersihkan tunak — bukan hanya berkas
    // otoritatif yang dinilai (Major Lina).
    let mut paths = vec![
        machine_write_path(config_dir, "models.json"),
        config_dir.join("models.json"),
    ];
    paths.dedup();
    for (index, models_path) in paths.into_iter().enumerate() {
        if !models_path.is_file() {
            continue;
        }
        // Hanya salinan root legacy yang dikarantina di cleanup;
        // berkas otoritatif korup ditinggal untuk ritual tulis/
        // backup staged yang menyebutnya (sumber backup tidak
        // disentuh backup).
        if index > 0 {
            if let Some(dest) = quarantine_corrupt_json(&models_path)? {
            crate::common::guard_receipt::record(format!(
                "guard: config korup berkas=models.json karantina={}",
                dest.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("conflicts")
            ));
                continue;
            }
        }
        let mut models_json = read_json_file(&models_path);
        if !models_json.is_object() {
            continue;
        }
        let before = models_json.clone();
        migrate_legacy_models_keys(config_dir, &models_json, None)?;
        strip_credential_fields(&mut models_json);
        if models_json != before {
            write_json_atomic(&models_path, &models_json, Some(0o600))?;
        }
    }
    Ok(())
}
