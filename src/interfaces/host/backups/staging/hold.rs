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

/// Penilaian satu berkas: provider ber-kredensial nyata
/// (ember "" = tanpa wadah provider), korup, atau tanpa
/// kredensial nyata (kosong/sidik/type/note saja).
enum Assessment {
    Providers(std::collections::BTreeSet<String>),
    Corrupt,
    NoCredential,
}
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

fn json_providers(bytes: &[u8], models: bool) -> Assessment {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return Assessment::Corrupt;
    };
    let Some(obj) = value.as_object() else {
        return Assessment::Corrupt;
    };
    let entries = models
        .then(|| obj.get("providers").and_then(|p| p.as_object()))
        .flatten()
        .unwrap_or(obj);
    let mut providers = std::collections::BTreeSet::new();
    for (name, entry) in entries {
        if credential_field(name) && value_has_credential(entry, true) {
            providers.insert(String::new());
        } else if entry.as_str().is_some_and(usable_secret)
            || value_has_credential(entry, false)
        {
            providers.insert(name.clone());
        }
    }
    if providers.is_empty() && value_has_credential(&value, false) {
        providers.insert(String::new());
    }
    if providers.is_empty() { Assessment::NoCredential }
    else { Assessment::Providers(providers) }
}

fn env_providers(bytes: &[u8]) -> Assessment {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Assessment::Corrupt;
    };
    let mut providers = std::collections::BTreeSet::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') { continue; }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((name, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        let value = match value.chars().next() {
            Some(q @ ('"' | '\'')) => value[1..].split(q).next().unwrap_or(""),
            _ => value.split('#').next().unwrap_or("").trim(),
        };
        if credential_field(name.trim()) && usable_secret(value) {
            providers.insert(name.trim().to_string());
        }
    }
    if providers.is_empty() { Assessment::NoCredential }
    else { Assessment::Providers(providers) }
}

/// Nilai satu jalur; tidak ada = tanpa kredensial, error
/// baca lain diteruskan (fail-closed di pemanggil).
fn assess(path: &Path, relative: &str) -> Result<Assessment, std::io::Error> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound =>
            return Ok(Assessment::NoCredential),
        Err(e) => return Err(e),
    };
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(Assessment::NoCredential);
    }
    Ok(if relative.ends_with(".env") { env_providers(&bytes) }
       else { json_providers(&bytes, relative.ends_with("models.json")) })
}

/// Sebab tahan, atau None bila boleh disapu (kandidat #62
/// per-provider): kandidat tanpa kredensial nyata tidak
/// menahan; kandidat ber-kredensial hanya dibebaskan padanan
/// aktif ber-provider sama persis. Symlink kandidat tidak
/// diikuti dan menahan; error lain fail-closed.
pub(super) fn hold_reason(entry: &Path, config_dir: &Path) -> Option<&'static str> {
    let mut sole_copy = false;
    for relative in CREDENTIAL_CANDIDATES {
        let candidate = entry.join(relative);
        match candidate.symlink_metadata() {
            Ok(meta) if meta.file_type().is_symlink() =>
                return Some("kandidat-symlink"),
            Ok(_) => {}
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound
                | std::io::ErrorKind::NotADirectory) => continue,
            Err(_) => return Some("kandidat-tidak-terbaca"),
        }
        let needed = match assess(&candidate, relative) {
            Ok(Assessment::Providers(providers)) => providers,
            Ok(_) => continue,
            Err(_) => return Some("kandidat-tidak-terbaca"),
        };
        match assess(&config_dir.join(relative), relative) {
            Ok(Assessment::Providers(active)) if needed.is_subset(&active) => {}
            Ok(Assessment::Corrupt) | Err(_) =>
                return Some("padanan-aktif-korup"),
            _ => sole_copy = true,
        }
    }
    sole_copy.then_some("salinan-kredensial-satu-satunya")
}
