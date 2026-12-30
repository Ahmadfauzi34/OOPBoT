//! Penilaian tahan staging (seam kandidat #62): kandidat
//! kredensial tetap, keadaan padanan aktif, sebab tahan.
//! Sehat per-provider lintas 6 jalur: kandidat hanya bebas
//! bila union provider aktif (auth/models/.env, system/ +
//! root) menutup semua provider kandidat. Kandidat dinilai
//! pola lebar (bentuk apa pun yang strip/migrasi kenali
//! menahan), aktif dinilai ketat bentuk yang pembaca nyata
//! pakai — aktif sehat-palsu tidak membebaskan salinan
//! satu-satunya. Kandidat korup ditahan: isinya tak terbukti
//! tanpa kunci. Symlink kandidat/aktif tidak diikuti.

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Kandidat kredensial tetap di entri + padanan aktifnya.
/// Tanpa walk rekursif = batas dinyatakan: di luar jalur ini
/// tetap tersapu. models dinilai system/ + root legacy.
const CREDENTIAL_CANDIDATES: [&str; 6] = ["system/auth.json", "auth.json",
    "system/.env", ".env", "system/models.json", "models.json"];

/// Penilaian satu berkas: provider ber-kredensial nyata
/// (ember "" = tanpa wadah provider, "env:<VAR>" = variabel
/// .env), korup, atau tanpa kredensial nyata (kosong/sidik/
/// type/note saja).
enum Assessment {
    Providers(BTreeSet<String>),
    Corrupt,
    NoCredential,
}

/// Pola nama kanonik strip/migrasi store
/// (`is_credential_field`), satu pengecualian konteks yang
/// disengaja: `scannedKeyFingerprint` bukan kredensial bagi
/// hold — berkas sidik-saja bukan salinan kunci satu-satunya,
/// walau strip membuang sidik dari models. Bukan drift:
/// perbedaan ini dinyatakan, grid nama dipaku tes di bawah.
fn credential_field(name: &str) -> bool {
    let n: String = name.chars().filter(|c| *c != '_' && *c != '-')
        .flat_map(|c| c.to_lowercase()).collect();
    n != "scannedkeyfingerprint"
        && crate::config::store::is_credential_field(name)
}
fn usable_secret(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty() && !matches!(text.to_lowercase().as_str(),
        "no-api-key" | "none" | "null" | "changeme" | "placeholder"
        | "your-api-key" | "your_api_key" | "xxx" | "***" | "todo")
        && !(text.starts_with('<') && text.ends_with('>')) }

/// Kandidat (pola lebar): turun ke semua nilai objek; string
/// hanya dihitung di bawah nama kredensial, jadi type-only/
/// note-only/sidik bukan kredensial dan metadata wadah tidak
/// menyamar jadi kunci.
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

/// Aktif auth.json (ketat, bentuk pembaca nyata): entri
/// string, atau apiKey/key/access/token/bearer string di
/// entri atau wadah `auth.*`. `auth:"oauth"`, refresh-only,
/// scannedApiKey-only bukan sehat — pembaca tidak memakainya.
fn strict_auth_entry(entry: &Value) -> bool {
    if entry.as_str().is_some_and(usable_secret) { return true; }
    let Some(obj) = entry.as_object() else { return false };
    let fields = ["apiKey", "key", "access", "accessToken",
        "access_token", "token", "bearer"];
    let hit = |o: &serde_json::Map<String, Value>| fields.iter()
        .any(|f| o.get(*f).and_then(|v| v.as_str()).is_some_and(usable_secret));
    hit(obj) || obj.get("auth").and_then(|a| a.as_object()).is_some_and(hit)
}

fn json_providers(bytes: &[u8], models: bool, active: bool) -> Assessment {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return Assessment::Corrupt;
    };
    let Some(obj) = value.as_object() else {
        return Assessment::Corrupt;
    };
    // Aktif models tanpa wadah `providers` bukan bentuk yang
    // pembaca/migrasi pakai: hanya field kredensial tingkat
    // atas (ember "") yang dinilai, bukan provider semu.
    let wrapped = models.then(|| obj.get("providers")
        .and_then(|p| p.as_object())).flatten();
    let entries = match (models, active, wrapped) {
        (true, true, None) => obj,
        (_, _, Some(providers)) => providers,
        _ => obj,
    };
    let mut providers = BTreeSet::new();
    // Models campuran: field kredensial tingkat atas di
    // samping `providers` tetap ember "" (kandidat maupun
    // aktif) — bentuk tanpa wadah menuntut padanan sama.
    if wrapped.is_some() {
        for (name, entry) in obj {
            if name != "providers" && credential_field(name)
                && value_has_credential(entry, true)
            {
                providers.insert(String::new());
            }
        }
    }
    for (name, entry) in entries {
        if credential_field(name) && value_has_credential(entry, true) {
            providers.insert(String::new());
        } else if models && active && wrapped.is_none() {
            continue;
        } else if active && !models {
            if strict_auth_entry(entry) { providers.insert(name.clone()); }
        } else if entry.as_str().is_some_and(usable_secret)
            || value_has_credential(entry, false)
        {
            providers.insert(name.clone());
        }
    }
    // Kandidat bersarang dalam tanpa wadah provider tetap
    // menahan (ember ""); aktif bentuk itu sehat-palsu.
    if providers.is_empty() && !active && value_has_credential(&value, false) {
        providers.insert(String::new());
    }
    if providers.is_empty() { Assessment::NoCredential }
    else { Assessment::Providers(providers) }
}

fn env_providers(bytes: &[u8]) -> Assessment {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Assessment::Corrupt;
    };
    // Kemunculan pertama per variabel menang (dotenvy:
    // set_var hanya bila nama belum ada) — kosong-dulu
    // berarti nilai efektif kosong walau baris berikut nyata.
    let mut vars: BTreeMap<String, bool> = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') { continue; }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((name, value)) = line.split_once('=') else { continue };
        let name = name.trim();
        if !credential_field(name) { continue; }
        let value = value.trim();
        let value = match value.chars().next() {
            Some(q @ ('"' | '\'')) => value[1..].split(q).next().unwrap_or(""),
            _ => value.split('#').next().unwrap_or("").trim(),
        };
        vars.entry(format!("env:{}", name))
            .or_insert_with(|| usable_secret(value));
    }
    let providers: BTreeSet<String> = vars.into_iter()
        .filter(|(_, usable)| *usable).map(|(name, _)| name).collect();
    if providers.is_empty() { Assessment::NoCredential }
    else { Assessment::Providers(providers) }
}

/// Symlink di komponen `system/` atau berkasnya sendiri:
/// tidak diikuti — aktif yang menunjuk kandidat sendiri
/// adalah sehat-palsu, kandidat lewat symlink tak dinilai.
fn symlinked(base: &Path, relative: &str) -> Result<bool, std::io::Error> {
    let mut path = base.to_path_buf();
    for part in relative.split('/') {
        path.push(part);
        match path.symlink_metadata() {
            Ok(meta) if meta.file_type().is_symlink() => return Ok(true),
            Ok(_) => {}
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound
                | std::io::ErrorKind::NotADirectory) => return Ok(false),
            Err(e) => return Err(e),
        }
    }
    Ok(false)
}

/// Nilai satu jalur; tidak ada = tanpa kredensial, error
/// baca lain diteruskan (fail-closed di pemanggil).
fn assess(base: &Path, relative: &str, active: bool)
    -> Result<Assessment, std::io::Error>
{
    let bytes = match std::fs::read(base.join(relative)) {
        Ok(bytes) => bytes,
        Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound
            | std::io::ErrorKind::NotADirectory) =>
            return Ok(Assessment::NoCredential),
        Err(e) => return Err(e),
    };
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(Assessment::NoCredential);
    }
    Ok(if relative.ends_with(".env") { env_providers(&bytes) }
       else { json_providers(&bytes, relative.ends_with("models.json"), active) })
}

/// Sebab tahan, atau None bila boleh disapu (kandidat #62):
/// union provider kandidat lintas 6 jalur harus tertutup
/// union provider aktif lintas 6 jalur. Kandidat korup/
/// symlink/tidak terbaca menahan; kandidat tanpa kredensial
/// nyata tidak. Aktif korup/symlink/tidak terbaca hanya
/// menahan bila provider kandidat belum tertutup jalur lain.
pub(super) fn hold_reason(entry: &Path, config_dir: &Path) -> Option<&'static str> {
    let mut needed = BTreeSet::new();
    for relative in CREDENTIAL_CANDIDATES {
        match symlinked(entry, relative) {
            Ok(true) => return Some("kandidat-symlink"),
            Ok(false) => {}
            Err(_) => return Some("kandidat-tidak-terbaca"),
        }
        match assess(entry, relative, false) {
            Ok(Assessment::Providers(providers)) => needed.extend(providers),
            Ok(Assessment::Corrupt) => return Some("kandidat-korup"),
            Ok(Assessment::NoCredential) => {}
            Err(_) => return Some("kandidat-tidak-terbaca"),
        }
    }
    if needed.is_empty() { return None; }
    let mut active = BTreeSet::new();
    let mut active_corrupt = false;
    for relative in CREDENTIAL_CANDIDATES {
        match symlinked(config_dir, relative) {
            Ok(true) => { active_corrupt = true; continue; }
            Ok(false) => {}
            Err(_) => { active_corrupt = true; continue; }
        }
        match assess(config_dir, relative, true) {
            Ok(Assessment::Providers(providers)) => active.extend(providers),
            Ok(Assessment::Corrupt) | Err(_) => active_corrupt = true,
            Ok(Assessment::NoCredential) => {}
        }
    }
    if needed.is_subset(&active) { None }
    else if active_corrupt { Some("padanan-aktif-korup") }
    else { Some("salinan-kredensial-satu-satunya") }
}

#[cfg(test)]
mod tests {
    use super::credential_field;

    /// Grid 55 nama: penilaian hold lama dipaku persis —
    /// kanonik strip sama kecuali sidik, yang di sini false.
    #[test]
    fn credential_field_grid_matches_hold_semantics() {
        let credential = [
            "apiKey", "api_key", "ApiKey", "tavilyApiKey", "apiKeys",
            "scannedApiKey", "token", "bearerToken", "access_token",
            "accessToken", "refreshToken", "tokens", "secret",
            "clientSecret", "secrets", "password", "passwords",
            "passwd", "userPwd", "pwd", "credential", "credentials",
            "privateKey", "privateKeys", "secretKey", "accessKey",
            "accessKeyId", "aws_secret_access_key", "encryptionKey",
            "signingKey", "sessionKey", "passphrase", "passphrases",
            "cookie", "sessionCookie", "cookies", "sessionId",
            "session_id", "session", "access", "key", "bearer",
            "auth", "authorization", "oauth", "refresh",
        ];
        assert_eq!(credential.len(), 46);
        for name in credential {
            assert!(credential_field(name), "{name} harus kredensial");
        }
        let safe = [
            "primaryKey", "sortKey", "monkey", "keyboard", "note",
            "type", "baseUrl", "scannedKeyFingerprint",
            "scanned_key_fingerprint",
        ];
        for name in safe {
            assert!(!credential_field(name), "{name} harus aman");
        }
    }
}
