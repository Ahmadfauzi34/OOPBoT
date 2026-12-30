//! Penilaian tahan staging (seam kandidat #62): kandidat
//! kredensial tetap, keadaan padanan aktif, sebab tahan.
//! Dipindah apa adanya dari staging.rs, nol perubahan perilaku;
//! penilaian per-provider masuk file ini di PR berikutnya.

use serde_json::Value;
use std::path::Path;

/// Kandidat kredensial tetap di entri + padanan aktifnya.
/// Tanpa walk rekursif = batas dinyatakan: di luar jalur ini
/// tetap tersapu. models dinilai system/ + root legacy.
const CREDENTIAL_CANDIDATES: [&str; 6] = ["system/auth.json", "auth.json",
    "system/.env", ".env", "system/models.json", "models.json"];

/// Healthy = terbaca + kredensial nyata; Corrupt = ada tapi
/// korup/tak terbaca; NoCredential = tak ada/kosong/sidik saja.
#[derive(PartialEq)]
enum ActiveState { Healthy, Corrupt, NoCredential }
fn credential_field(name: &str) -> bool {
    let normalized: String = name
        .chars()
        .filter(|c| *c != '_' && *c != '-')
        .flat_map(|c| c.to_lowercase())
        .collect();
    if normalized == "scannedkeyfingerprint" {
        return false;
    }
    ["apikey", "accesstoken", "refreshtoken", "secretkey", "privatekey",
     "encryptionkey", "signingkey", "sessionkey", "accesskeyid", "accesskey",
     "passphrase", "password", "passwd", "credentials", "credential",
     "token", "secret", "cookies", "cookie", "sessionid"]
    .iter()
    .any(|suffix| normalized.ends_with(suffix))
        || matches!(normalized.as_str(),
            "access" | "key" | "bearer" | "pwd" | "session"
            | "auth" | "authorization" | "oauth" | "refresh")
}
fn usable_secret(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty() && text != "no-api-key" }

/// Turun ke semua nilai objek (wadah `auth.*` reader nyata
/// ikut dinilai); string hanya dihitung di bawah nama
/// kredensial, jadi type-only/note-only/sidik tetap bukan
/// sehat dan metadata wadah tidak menyamar jadi kunci.
fn value_has_credential(value: &Value, parent_credential: bool) -> bool {
    match value {
        Value::String(text) => parent_credential && usable_secret(text),
        Value::Array(items) =>
            items.iter().any(|i| value_has_credential(i, parent_credential)),
        Value::Object(obj) => obj.iter().any(|(n, v)| {
            credential_field(n) && value_has_credential(v, true)
                || !matches!(v, Value::String(_)) && value_has_credential(v, false)
        }),
        _ => false,
    }
}

fn json_active_state(bytes: &[u8], models: bool) -> ActiveState {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return ActiveState::Corrupt;
    };
    let Some(obj) = value.as_object() else {
        return ActiveState::Corrupt;
    };
    let providers = models
        .then(|| obj.get("providers").and_then(|p| p.as_object())).flatten();
    let entries: Vec<&Value> = match providers {
        Some(providers) => providers.values().collect(),
        None => obj.values().collect() };
    let healthy = entries.iter().any(|entry| {
        entry.as_str().is_some_and(usable_secret) || value_has_credential(entry, false)
    }) || (providers.is_none() && value_has_credential(&value, false));
    if healthy { ActiveState::Healthy } else { ActiveState::NoCredential }
}

fn env_active_state(bytes: &[u8]) -> ActiveState {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return ActiveState::Corrupt;
    };
    let healthy = text.lines().any(|line| {
        let line = line.trim();
        if line.starts_with('#') {
            return false; // komentar bukan variabel
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((name, value)) = line.split_once('=') else { return false };
        let value = value.trim();
        // Nilai terkuot utuh; tak terkuot, komentar sebaris
        // dipotong (`KEY= # lama` = kosong, bukan kunci).
        let value = match value.chars().next() {
            Some(q @ ('"' | '\'')) => value[1..].split(q).next().unwrap_or(""),
            _ => value.split('#').next().unwrap_or("").trim(),
        };
        credential_field(name.trim()) && usable_secret(value)
    });
    if healthy { ActiveState::Healthy } else { ActiveState::NoCredential }
}

/// Padanan aktif satu jalur; ada tapi tak terbaca = korup.
fn active_state(config_dir: &Path, relative: &str) -> ActiveState {
    let path = config_dir.join(relative);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound =>
            return ActiveState::NoCredential,
        Err(_) => return ActiveState::Corrupt,
    };
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return ActiveState::NoCredential;
    }
    if relative.ends_with(".env") {
        env_active_state(&bytes)
    } else {
        json_active_state(&bytes, relative.ends_with("models.json"))
    }
}

/// Sebab tahan, atau None bila boleh disapu: tiap kandidat
/// hadir wajib padanan aktif sehat. Symlink kandidat hadir
/// tanpa diikuti; error metadata lain fail-closed.
pub(super) fn hold_reason(entry: &Path, config_dir: &Path) -> Option<&'static str> {
    let mut sole_copy = false;
    for relative in CREDENTIAL_CANDIDATES {
        match entry.join(relative).symlink_metadata() {
            Ok(_) => {}
            // NotADirectory: entri berbentuk berkas, kandidat
            // di bawahnya logis tidak bisa ada — bukan tahan.
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound
                | std::io::ErrorKind::NotADirectory) => continue,
            Err(_) => return Some("kandidat-tidak-terbaca"),
        }
        match active_state(config_dir, relative) {
            ActiveState::Healthy => {}
            ActiveState::Corrupt => return Some("padanan-aktif-korup"),
            ActiveState::NoCredential => sole_copy = true,
        }
    }
    sole_copy.then_some("salinan-kredensial-satu-satunya")
}
