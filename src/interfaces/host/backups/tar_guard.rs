//! Seam tar backup/restore (Fase A PR3): baca manifest +
//! daftar entri arsip, validasi path entri, deteksi entri
//! link, dan escape pola --exclude. Fase A PR4 (C2 Pilihan B):
//! nama link/config-mesin ambigu ditolak fail-closed sebelum
//! ekstrak; nama workspace/memori non-link yang sah lolos.

use super::{
    BACKUP_CREDENTIAL_EXCLUDED, BACKUP_EXCLUDED, BACKUP_FORMAT,
    BACKUP_SYSTEM_EXCLUDED, BACKUP_VERSION,
};
use serde_json::Value;
use std::path::Path;

pub(in crate::interfaces::host) fn read_backup_manifest_from_tar(
    archive: &Path,
) -> Result<(Value, Vec<String>), (&'static str, &'static str, String)> {
    let list_out = std::process::Command::new("tar")
        .arg("-tzf")
        .arg(archive)
        .output()
        .map_err(|e| {
            (
                "bad_backup",
                "backup_unreadable",
                format!("tar failed: {}", e),
            )
        })?;
    if !list_out.status.success() {
        return Err((
            "bad_backup",
            "backup_damaged",
            format!(
                "The backup is damaged: {}",
                String::from_utf8_lossy(&list_out.stderr).trim()
            ),
        ));
    }
    let raw_list = String::from_utf8_lossy(&list_out.stdout);
    let entries: Vec<String> = raw_list
        .lines()
        .map(|l| l.trim().trim_start_matches("./").to_string())
        .filter(|l| !l.is_empty())
        .collect();
    if entries.is_empty() {
        return Err((
            "not_backup",
            "archive_empty",
            "The archive is empty".to_string(),
        ));
    }
    let first_raw = raw_list.lines().next().unwrap_or("").trim();
    if entries[0] != "manifest.json" {
        return Err((
            "not_backup",
            "backup_not_oopbot",
            "This file is not an OOPBoT configuration backup".to_string(),
        ));
    }

    let manifest_out = std::process::Command::new("tar")
        .arg("-xOzf")
        .arg(archive)
        .arg(first_raw)
        .output()
        .map_err(|e| {
            (
                "bad_backup",
                "backup_unreadable",
                format!("tar read failed: {}", e),
            )
        })?;
    if !manifest_out.status.success() {
        return Err((
            "not_backup",
            "backup_not_oopbot",
            "This file is not an OOPBoT configuration backup".to_string(),
        ));
    }
    let parsed: Value = serde_json::from_slice(&manifest_out.stdout).map_err(|_| {
        (
            "not_backup",
            "backup_not_oopbot",
            "This file is not an OOPBoT configuration backup".to_string(),
        )
    })?;
    if parsed.get("format").and_then(|v| v.as_str()) != Some(BACKUP_FORMAT) {
        return Err((
            "not_backup",
            "backup_not_oopbot",
            "This file is not an OOPBoT configuration backup".to_string(),
        ));
    }
    if parsed.get("version").and_then(|v| v.as_u64()) != Some(BACKUP_VERSION) {
        return Err((
            "backup_version",
            "backup_from_newer_oopbot",
            "This backup is from a newer OOPBoT; update OOPBoT to restore it".to_string(),
        ));
    }
    Ok((parsed, entries))
}

pub(in crate::interfaces::host) fn validate_backup_entries(
    entries: &[String],
) -> Result<(), (&'static str, &'static str, String)> {
    let mut seen_paths = std::collections::HashSet::new();
    for raw_entry in entries.iter().skip(1) {
        let trimmed = raw_entry.trim_end_matches('/');
        if trimmed.is_empty() || trimmed == "config" {
            continue;
        }
        if !trimmed.starts_with("config/") {
            return Err((
                "bad_backup",
                "backup_path_outside_config",
                format!(
                    "The backup holds a file outside the configuration: {}",
                    trimmed
                ),
            ));
        }
        let rel = &trimmed["config/".len()..];
        let segs: Vec<&str> = rel.split('/').collect();
        if segs
            .iter()
            .any(|s| s.is_empty() || *s == "." || *s == ".." || s.contains('\0'))
        {
            return Err((
                "bad_backup",
                "backup_path_unsafe",
                format!("The backup holds an unsafe path: {}", trimmed),
            ));
        }
        if let Some(first) = segs.first() {
            if BACKUP_EXCLUDED.contains(first) {
                return Err((
                    "bad_backup",
                    "backup_holds_excluded",
                    format!("The backup holds {}, which a restore never replaces", first),
                ));
            }
            if *first == "system" {
                if let Some(second) = segs.get(1) {
                    // Credential entries in an old backup are allowed
                    // through validation and skipped at restore time
                    // (never landed), not rejected wholesale.
                    if BACKUP_SYSTEM_EXCLUDED.contains(second)
                        && !BACKUP_CREDENTIAL_EXCLUDED.contains(second)
                        && *second != "conflicts"
                    {
                        return Err((
                            "bad_backup",
                            "backup_holds_excluded",
                            format!(
                                "The backup holds system/{}, which a restore never replaces",
                                second
                            ),
                        ));
                    }
                }
            }
        }
        if !seen_paths.insert(rel.to_string()) {
            return Err((
                "bad_backup",
                "backup_path_twice",
                format!("The backup holds {} twice", rel),
            ));
        }
    }
    Ok(())
}

pub(super) fn tar_exclude_escape(rel: &str) -> String {
    // Pola --exclude adalah glob fnmatch: nama berisi [ ] * ?
    // tidak boleh mengubah arti pola pengecualian link.
    let mut out = String::with_capacity(rel.len());
    for c in rel.chars() {
        if matches!(c, '[' | ']' | '*' | '?' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Nama yang tidak bisa dibaca balik persis dari listing tar
/// teks: spasi ganda/tepi runtuh atau ter-trim di parse lama,
/// backslash adalah bentuk ter-escape GNU untuk newline/tab/
/// non-UTF8 (dan nama backslash sah ikut tertolak, dinyatakan),
/// ` -> `/` link to ` adalah pemisah target di baris verbose.
fn ambiguous_name(name: &str) -> bool {
    name.contains('\\')
        || name.contains("  ")
        || name.contains(" -> ")
        || name.contains(" link to ")
        || name.chars().any(|c| c.is_control() || c == '\u{fffd}')
        || name
            .split('/')
            .any(|seg| seg.starts_with(' ') || seg.ends_with(' '))
}

fn ambiguous_err(name: &str) -> String {
    format!(
        "ambiguous backup entry name {:?}: restore stopped before \
         extraction; extract the archive manually outside the app \
         and import the files you need",
        name
    )
}

fn is_entry_line(line: &str) -> bool {
    let mode = line.split(' ').next().unwrap_or("");
    mode.len() == 10
        && "-dlhbcps".contains(mode.chars().next().unwrap_or(' '))
        && mode[1..].chars().all(|c| "rwxstST-".contains(c))
}

/// Keputusan murni atas dua listing mentah (tanpa trim): nama
/// `-tzf` dan baris `-tvzf`. Nama link dicari sebagai sufiks
/// yang cocok persis nama mentah, bukan posisi field, agar
/// gramatika verbose varian tar perangkat tidak dikunci.
fn parse_link_entries(raw: &[String], verbose: &[String]) -> Result<Vec<String>, String> {
    // Hitungan global: newline di nama (varian tanpa quoting)
    // memecah satu entri jadi baris kelanjutan non-entri.
    if raw.len() != verbose.len() || verbose.iter().any(|l| !is_entry_line(l)) {
        return Err(format!(
            "ambiguous backup archive listing ({} names, {} entries): \
             restore stopped before extraction; extract the archive \
             manually outside the app and import the files you need",
            raw.len(),
            verbose.len()
        ));
    }
    // Area config mesin tidak pernah sah ambigu; workspace/
    // memori non-link ber-spasi ganda/tepi tidak dihukum.
    for name in raw {
        let name = name.strip_prefix("./").unwrap_or(name);
        if name.starts_with("config/")
            && !name.starts_with("config/workspace/")
            && !name.starts_with("config/memori/")
            && ambiguous_name(name)
        {
            return Err(ambiguous_err(name));
        }
    }
    let mut links = Vec::new();
    for line in verbose {
        let kind = line.chars().next().unwrap_or('-');
        if kind != 'l' && kind != 'h' {
            continue;
        }
        // Sufiks-cocok terpanjang: nama mentah persis, diikuti
        // pemisah target. Tak ada yang cocok = ambigu.
        let mut best: Option<(&str, &str)> = None;
        for candidate in raw {
            for sep in [" -> ", " link to "] {
                let needle = format!(" {}{}", candidate, sep);
                if let Some(at) = line.find(&needle) {
                    let target = &line[at + needle.len()..];
                    if best.is_none_or(|(b, _)| candidate.len() > b.len()) {
                        best = Some((candidate, target));
                    }
                }
            }
        }
        let Some((name, target)) = best else {
            return Err(ambiguous_err(line));
        };
        let name = name.strip_prefix("./").unwrap_or(name);
        if ambiguous_name(name) {
            return Err(ambiguous_err(name));
        }
        // Symlink: hanya rel nama link yang di-exclude, target
        // sah (mis. settings.json) tidak ikut terbuang.
        // Hardlink beda: dua nama satu inode, nama regular
        // pertamanya membawa isi yang sama, jadi kedua nama
        // config/ di-exclude seperti perilaku base — berkas
        // sah yang di-hardlink ikut terbuang, dinyatakan.
        let target = target.strip_prefix("./").unwrap_or(target);
        if target.starts_with("config/") && ambiguous_name(target) {
            return Err(ambiguous_err(target));
        }
        let Some(rel) = name.strip_prefix("config/") else {
            return Err(format!("link entry outside config/: {:?}", line));
        };
        links.push(rel.to_string());
        if kind == 'h' {
            if let Some(target_rel) = target.strip_prefix("config/") {
                if target_rel != rel {
                    links.push(target_rel.to_string());
                }
            }
        }
    }
    Ok(links)
}

fn tar_listing(archive: &Path, flag: &str) -> Result<Vec<String>, String> {
    let out = std::process::Command::new("tar")
        .arg(flag)
        .arg(archive)
        .output()
        .map_err(|e| format!("tar failed: {}", e))?;
    if !out.status.success() {
        return Err(format!(
            "tar listing failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    // Baris mentah tanpa trim: spasi tepi nama adalah bukti
    // ambiguitas, bukan sampah format.
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines: Vec<String> = text.split('\n').map(|l| l.to_string()).collect();
    if lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    Ok(lines)
}

/// Entri link (symlink/hardlink) di arsip. Hardlink hasil
/// ekstrak tampak berkas biasa, jadi daftar ini satu-satunya
/// cara mengenalinya sebelum mendarat. Deteksi gagal atau
/// nama ambigu = Err dan restore berhenti (fail-closed).
pub(in crate::interfaces::host) fn tar_link_entries(archive: &Path) -> Result<Vec<String>, String> {
    let raw = tar_listing(archive, "-tzf")?;
    let verbose = tar_listing(archive, "-tvzf")?;
    parse_link_entries(&raw, &verbose)
}

#[cfg(test)]
mod tests;
