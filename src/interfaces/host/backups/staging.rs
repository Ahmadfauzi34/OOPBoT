//! Seam staging backup/restore: sapuan staging basi sisa crash
//! + helper fs. Major 1 (pilihan A): `.old-`/`.restore-` basi
//! ditahan ber-receipt bila bisa jadi salinan kredensial satu-satunya.

use super::backups_dir;
use serde_json::Value;
use std::path::Path;

pub(super) fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(()) }

/// Sapu staging sisa crash; ambang umur menjaga proses lain.
fn staging_owner_pid(name: &str, base: &str) -> Option<u32> {
    // .staging-<pid>-<seq>, .<arsip>.partial-<pid>,
    // <base>.restore-<ms>-<pid>-<seq>, <base>.old-<ms>-<pid>-<seq>
    let tail = if let Some(t) = name.strip_prefix(".staging-") {
        t.split('-').next()?
    } else if let Some(idx) = name.rfind(".partial-") {
        &name[idx + ".partial-".len()..]
    } else if let Some(t) = name
        .strip_prefix(&format!("{}.restore-", base))
        .or_else(|| name.strip_prefix(&format!("{}.old-", base)))
    {
        t.split('-').nth(1)?
    } else {
        return None;
    };
    tail.parse().ok()
}

fn process_alive(pid: u32) -> bool {
    #[cfg(unix)]
    { Path::new(&format!("/proc/{}", pid)).exists() }
    #[cfg(not(unix))]
    { let _ = pid; true }
}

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
fn hold_reason(entry: &Path, config_dir: &Path) -> Option<&'static str> {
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

pub(in crate::interfaces::host) fn sweep_stale_backup_staging(config_dir: &Path) {
    sweep_stale_backup_staging_older_than(config_dir, std::time::Duration::from_secs(3600)) }

pub(in crate::interfaces::host) fn sweep_stale_backup_staging_older_than(
    config_dir: &Path,
    max_age: std::time::Duration,
) {
    for line in sweep_receipts(config_dir, max_age) {
        crate::common::guard_receipt::record(line);
    }
}

/// Sapuan + baris receipt: ditahan per entri (path persis,
/// ditulis lagi tiap sapuan; dedup guard.log menahan spam)
/// dan jumlah yang benar-benar disapu saja.
fn sweep_receipts(config_dir: &Path, max_age: std::time::Duration) -> Vec<String> {
    let parent = config_dir.parent().unwrap_or(config_dir);
    let base = config_dir.file_name().and_then(|s| s.to_str()).unwrap_or("agent");
    let mut removed = 0usize;
    let mut receipts = Vec::new();
    for dir in [backups_dir(config_dir), parent.to_path_buf()] {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let protected = name.starts_with(&format!("{}.restore-", base))
                || name.starts_with(&format!("{}.old-", base));
            let is_staging = name.starts_with(".staging-")
                || (name.starts_with('.') && name.contains(".partial-")) || protected;
            if !is_staging { continue; }
            // Pid pemilik staging tertanam di nama: proses mati
            // disapu seketika (plaintext tidak menunggu 1 jam),
            // proses hidup dipertahankan berapa pun umurnya.
            // Nama tak terparse pid jatuh ke ambang umur.
            let owner = staging_owner_pid(&name, base);
            let stale = match owner {
                Some(pid) if pid == std::process::id() => false,
                Some(pid) => !process_alive(pid),
                None => entry
                    .path()
                    .symlink_metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age >= max_age),
            };
            if !stale { continue; }
            // Major 1: tahan ber-receipt, tanpa paksa-hapus umur.
            if protected {
                if let Some(reason) = hold_reason(&entry.path(), config_dir) {
                    receipts.push(format!(
                        "guard: staging ditahan sebab={} path={}",
                        reason, entry.path().display()));
                    continue;
                }
            }
            if remove_any(&entry.path()).is_ok() { removed += 1; }
        }
    }
    if removed > 0 {
        receipts.push(format!("guard: staging backup basi disapu jumlah={}", removed));
    }
    receipts
}

pub(super) fn remove_any(path: &Path) -> Result<(), String> {
    let meta = path
        .symlink_metadata()
        .map_err(|e| format!("{}: {}", path.display(), e))?;
    let res = if meta.is_dir() && !meta.file_type().is_symlink() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    res.map_err(|e| format!("{}: {}", path.display(), e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn root(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "oopbot_staging_hold_{}_{}_{}", name, std::process::id(), nanos));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".oopbot")).unwrap();
        dir
    }

    fn write(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap(); }

    fn sweep(config: &Path) -> Vec<String> {
        sweep_receipts(config, std::time::Duration::from_secs(3600)) }

    #[test]
    fn sole_auth_held_exact_path_then_healthy_active_sweeps() {
        let root = root("sole");
        let config = root.join(".oopbot");
        let old = root.join(".oopbot.old-1-2147483647-3");
        write(&old.join("system/auth.json"), "{\"g\":{\"apiKey\":\"k\"}}");
        let receipts = sweep(&config);
        assert!(old.exists());
        assert_eq!(receipts, vec![format!(
            "guard: staging ditahan sebab=salinan-kredensial-satu-satunya path={}",
            old.display())]);
        assert_eq!(sweep(&config), receipts, "sapuan ulang menulis lagi");
        write(&config.join("system/auth.json"), "{corrupt");
        assert!(sweep(&config)[0].contains("sebab=padanan-aktif-korup"));
        write(&config.join("system/auth.json"),
              "{\"g\":{\"scannedKeyFingerprint\":\"abc\"}}" );
        assert!(sweep(&config)[0].contains("salinan-kredensial-satu-satunya"));
        assert!(old.exists());
        write(&config.join("system/auth.json"), "{\"g\":{\"apiKey\":\"baru\"}}");
        assert_eq!(sweep(&config),
                   vec!["guard: staging backup basi disapu jumlah=1"]);
        assert!(!old.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_models_env_held_staging_shapes_and_clean_old_swept() {
        let root = root("shapes");
        let config = root.join(".oopbot");
        let held = [
            root.join(".oopbot.restore-1-2147483647-3"),
            root.join(".oopbot.old-2-2147483647-3"),
            root.join(".oopbot.old-3-2147483647-3"),
        ];
        write(&held[0].join("system/auth.json"), "{\"g\":{\"apiKey\":\"k\"}}");
        write(&held[1].join("models.json"),
              "{\"providers\":{\"g\":{\"apiKey\":\"legacy\"}}}");
        write(&held[2].join("system/.env"), "GEMINI_API_KEY=k\n");
        // Aktif hanya komentar + nilai kosong berkomentar:
        // bukan sehat, old .env tetap tertahan (M1).
        write(&config.join("system/.env"),
              "#GEMINI_API_KEY=k\nGEMINI_API_KEY= # lama\n");
        let swept = [
            root.join(".staging-2147483647-1"),
            root.join(".x.tar.gz.partial-2147483647"),
            root.join(".oopbot.old-4-2147483647-3"),
            root.join(".oopbot.old-5-2147483647-3"), // berkas, bukan dir
        ];
        write(&swept[0].join("system/auth.json"), "{\"g\":{\"apiKey\":\"k\"}}");
        write(&swept[1].join("auth.json"), "{\"g\":{\"apiKey\":\"k\"}}");
        write(&swept[2].join("system/settings.json"), "{}");
        write(&swept[3], "bukan direktori");
        let receipts = sweep(&config);
        assert!(held.iter().all(|p| p.exists()));
        assert!(swept.iter().all(|p| !p.exists()));
        assert!(receipts.contains(
            &"guard: staging backup basi disapu jumlah=4".to_string()));
        assert_eq!(receipts.iter().filter(|l| l.contains("ditahan")).count(), 3);
        // type-only di wadah auth bukan sehat; auth.apiKey
        // bentuk reader nyata sehat -> old auth tersapu (M2),
        // .env aktif nyata membebaskan old .env (kontrol M1).
        write(&config.join("system/auth.json"),
              "{\"g\":{\"auth\":{\"type\":\"oauth\"}}}" );
        sweep(&config);
        assert!(held[0].exists());
        write(&config.join("system/auth.json"),
              "{\"g\":{\"auth\":{\"apiKey\":\"k\"}}}" );
        write(&config.join("system/.env"), "GEMINI_API_KEY=nyata\n");
        sweep(&config);
        assert!(!held[0].exists() && !held[2].exists() && held[1].exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
