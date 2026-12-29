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

/// Nama field kredensial dinilai dari pola nama ternormalisasi
/// (huruf kecil, `_`/`-` dibuang), bukan daftar persis saja:
/// sufiks `apikey` menangkap `tavilyApiKey`/`api_key`/`ApiKey`,
/// sufiks token/secret/password/credential menangkap varian
/// `bearerToken`/`clientSecret`/`credentials`. Batas jujurnya:
/// rahasia di field bernama netral (mis. `note`) tidak dinilai —
/// karena itu backup juga mengecualikan berkas kredensial dan
/// `conflicts/` di kedalaman berapa pun, bukan hanya strip ini.
fn is_credential_field(name: &str) -> bool {
    let n: String = name
        .chars()
        .filter(|c| *c != '_' && *c != '-')
        .flat_map(|c| c.to_lowercase())
        .collect();
    matches!(
        n.as_str(),
        "apikey"
            | "scannedapikey"
            | "scannedkeyfingerprint"
            | "token"
            | "accesstoken"
            | "access"
            | "key"
            | "refreshtoken"
            | "secret"
            | "password"
            | "authorization"
            | "bearer"
            | "credential"
            | "credentials"
            | "privatekey"
            | "auth"
    ) || n.ends_with("apikey")
        || n.ends_with("token")
        || n.ends_with("secret")
        || n.ends_with("password")
        || n.ends_with("credential")
        || n.ends_with("credentials")
        || n.ends_with("privatekey")
        // Bentuk jamak + nama lazim lain: apiKeys/tokens/secrets,
        // passwd/pwd (termasuk userPwd), cookie/cookies/session
        // (termasuk sessionCookie, sessionId/session_id).
        || n.ends_with("apikeys")
        || n.ends_with("tokens")
        || n.ends_with("secrets")
        || n.ends_with("passwords")
        || n.ends_with("privatekeys")
        || matches!(n.as_str(), "passwd" | "pwd" | "cookie" | "session")
        || n.ends_with("passwd")
        || n.ends_with("pwd")
        || n.ends_with("cookie")
        || n.ends_with("cookies")
        || n.ends_with("sessionid")
        // Sufiks eksplisit daftar formal #60 (bukan generik
        // `*key`: monkey/keyboard tetap aman): secretKey,
        // accessKeyId/aws_secret_access_key, encryptionKey,
        // signingKey, sessionKey, passphrase.
        || n.ends_with("secretkey")
        || n.ends_with("accesskey")
        || n.ends_with("accesskeyid")
        || n.ends_with("encryptionkey")
        || n.ends_with("signingkey")
        || n.ends_with("sessionkey")
        || n.ends_with("passphrase")
        || n.ends_with("passphrases")
        || matches!(n.as_str(), "oauth" | "refresh")
}

/// URL config bisa membawa kredensial tertanam
/// (`https://user:pass@host/?api_key=…`): buang userinfo dan
/// parameter query sensitif, sisanya dipertahankan.
fn sanitize_param_pairs(raw: &str) -> String {
    // Pemisah parameter bisa `&` atau `;` (fragment OAuth
    // `#state=ok;access_token=…`): nilai keduanya, pemisah
    // pasangan yang dipertahankan tidak diubah.
    let mut segments: Vec<(&str, Option<char>)> = Vec::new();
    let mut start = 0;
    for (i, c) in raw.char_indices() {
        if c == '&' || c == ';' {
            segments.push((&raw[start..i], Some(c)));
            start = i + c.len_utf8();
        }
    }
    segments.push((&raw[start..], None));
    let kept: Vec<(&str, Option<char>)> = segments
        .into_iter()
        .filter(|(pair, _)| {
            let key = pair.split('=').next().unwrap_or("");
            // Nama persen-terkode dinilai sesudah decode:
            // `api%5Fkey=` adalah api_key, bukan nama netral.
            !is_credential_field(&percent_decode(key))
        })
        .collect();
    let mut out = String::new();
    for (i, (pair, delim)) in kept.iter().enumerate() {
        out.push_str(pair);
        if i + 1 < kept.len() {
            out.push(delim.unwrap_or('&'));
        }
    }
    out
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let decoded = if bytes[i] == b'%' && i + 2 < bytes.len() {
            match (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                (Some(hi), Some(lo)) => Some((hi * 16 + lo) as u8),
                _ => None,
            }
        } else {
            None
        };
        if let Some(byte) = decoded {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn sanitize_url_string(raw: &str) -> String {
    // Scheme-relative `//user:pass@host/?secretKey=…` membawa
    // kredensial yang sama tanpa skema; nilai sama.
    let (scheme, rest) = if let Some(rest) = raw.strip_prefix("//") {
        ("//", rest)
    } else {
        let Some(scheme_end) = raw.find("://") else {
            return raw.to_string();
        };
        raw.split_at(scheme_end + 3)
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(authority_end);
    let authority = match authority.rfind('@') {
        Some(at) => &authority[at + 1..],
        None => authority,
    };
    let tail = match tail.split_once('?') {
        Some((path, query)) => {
            let (query, fragment) = match query.split_once('#') {
                Some((q, f)) => (q, Some(f)),
                None => (query, None),
            };
            let kept = sanitize_param_pairs(query);
            let mut out = path.to_string();
            if !kept.is_empty() {
                out.push('?');
                out.push_str(&kept);
            }
            if let Some(f) = fragment {
                // Fragment bisa membawa token OAuth
                // (#access_token=…): nilai sama seperti query.
                let kept_frag = sanitize_param_pairs(f);
                if !kept_frag.is_empty() {
                    out.push('#');
                    out.push_str(&kept_frag);
                }
            }
            out
        }
        None => match tail.split_once('#') {
            Some((path, fragment)) => {
                let kept_frag = sanitize_param_pairs(fragment);
                if kept_frag.is_empty() {
                    path.to_string()
                } else {
                    format!("{}#{}", path, kept_frag)
                }
            }
            None => tail.to_string(),
        },
    };
    format!("{}{}{}", scheme, authority, tail)
}

/// Buang field kredensial duplikat secara rekursif. auth.json
/// (0o600) satu-satunya sumber kunci provider; models/settings
/// staged backup tidak menyimpan salinannya. Pengecualian:
/// penanda keyless `no-api-key` bukan kredensial. Objek `auth`
/// yang masih punya isi non-kredensial dipertahankan sesudah
/// isinya dibersihkan; string URL dibersihkan userinfo/query-nya.
pub(crate) fn strip_credential_fields(value: &mut Value) {
    match value {
        Value::Object(obj) => {
            let keys: Vec<String> = obj.keys().cloned().collect();
            for k in keys {
                let remove = {
                    let v = &obj[&k];
                    is_credential_field(&k)
                        && v.as_str() != Some("no-api-key")
                        && !(k.eq_ignore_ascii_case("auth") && v.is_object())
                };
                if remove {
                    obj.remove(&k);
                } else if let Some(v) = obj.get_mut(&k) {
                    strip_credential_fields(v);
                    if k.eq_ignore_ascii_case("auth") && v.as_object().is_some_and(|o| o.is_empty())
                    {
                        obj.remove(&k);
                    }
                }
            }
        }
        Value::Array(items) => {
            for v in items {
                strip_credential_fields(v);
            }
        }
        Value::String(text) => {
            *text = sanitize_url_string(text);
        }
        _ => {}
    }
}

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
fn legacy_provider_key(entry: &Value) -> Option<(String, &'static str)> {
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
fn with_env_mirror_synced<T>(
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
