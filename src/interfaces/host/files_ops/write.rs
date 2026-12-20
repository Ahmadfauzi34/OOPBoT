//! Editor write family: hash-guarded atomic text save.

use super::common::refused;
use super::super::browse_files::{describe_files_io_error, resolve_scoped_path, FilesErr};
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

/// The editor's size bound, the same 2 MiB the read path serves as text.
pub(super) const TEXT_LIMIT: u64 = 2 * 1024 * 1024;

/// Saves [req]'s text over the file at its path (tahap 3 editor): the
/// caller carries the content hash its read returned, and a file whose
/// current hash differs — the agent wrote meanwhile — is refused as
/// `files_conflict` unless the caller forces the overwrite after asking
/// the user. The write itself is atomic: a temp file in the same folder,
/// then rename over, so a crash never leaves a half-written file.
/// Directories, special files, symlinks, binary (non-UTF-8) files, and
/// anything past [TEXT_LIMIT] are refused; the path stays confined by
/// `resolve_scoped_path` like every other files request.
pub(in super::super) fn write_file(req: &Value, root: &str) -> Result<Value, FilesErr> {
    let raw = req["path"].as_str().unwrap_or(".");
    let content = req["content"].as_str().ok_or_else(|| {
        refused("files_write_refused", "This file can't be edited here.")
    })?;
    if content.len() as u64 > TEXT_LIMIT || content.contains('\0') {
        return Err(refused(
            "files_write_refused",
            "This file can't be edited here.",
        ));
    }
    let (canonical_root, target) = resolve_scoped_path(root, raw)?;
    // Judge the entry itself: writing through a symlink would edit
    // wherever it points, so a link is refused like rename refuses it.
    let lexical = canonical_root.join(raw.replace('\\', "/"));
    let meta = std::fs::symlink_metadata(&lexical).map_err(|e| describe_files_io_error(&e))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(refused(
            "files_write_refused",
            "This file can't be edited here.",
        ));
    }
    if meta.len() > TEXT_LIMIT {
        return Err(refused(
            "files_write_refused",
            "This file can't be edited here.",
        ));
    }
    let current = std::fs::read(&target).map_err(|e| describe_files_io_error(&e))?;
    if std::str::from_utf8(&current).is_err() || current.contains(&0) {
        return Err(refused(
            "files_write_refused",
            "This file can't be edited here.",
        ));
    }
    let force = req["force"].as_bool().unwrap_or(false);
    if !force && req["baseHash"].as_str() != Some(super::super::git::sha256_hex(&current).as_str()) {
        return Err(refused(
            "files_conflict",
            "This file changed since you opened it.",
        ));
    }
    let parent = target
        .parent()
        .ok_or_else(|| refused("files_write_refused", "This file can't be edited here."))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp = parent.join(format!(".oopbot-write-{}-{}.tmp", std::process::id(), stamp));
    let written = (|| -> std::io::Result<()> {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        // Keep the original's permissions: the rename swaps the inode.
        std::fs::set_permissions(&temp, meta.permissions())?;
        std::fs::rename(&temp, &target)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&temp);
        return Err(describe_files_io_error(&e));
    }
    Ok(json!({
        "path": raw,
        "size": content.len(),
        "hash": super::super::git::sha256_hex(content.as_bytes()),
    }))
}
