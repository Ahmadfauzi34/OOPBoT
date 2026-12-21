//! Chunk family: sequential download/upload chunks.

use super::common::refused;
use super::super::browse_files::{
    decode_base64, describe_files_io_error, encode_base64, name_taken_err, rel_join,
    rename_noreplace, resolve_scoped_path, valid_entry_name, FilesErr,
};
use serde_json::{json, Value};

/// One chunk of a download/upload, raw bytes before base64: 512 KiB keeps
/// the JSON line (~683 KiB encoded) well under any line bound.
pub(super) const CHUNK_LIMIT: u64 = 512 * 1024;

/// The upload size bound, decided before tahap 4 was built (grill
/// condition 7): 32 MiB. Bigger files belong to a real transfer tool,
/// not a JSON-line protocol through Termux.
pub(super) const UPLOAD_LIMIT: u64 = 32 * 1024 * 1024;

/// `oopbot_files_read_chunk`: [offset, offset+limit) of the file at the
/// request's path, base64, with the file's [size] and whether this chunk
/// reaches its end — how a file leaves the root (download/share/open)
/// without one giant JSON line. Directories and special files refuse;
/// the path stays confined by `resolve_scoped_path`.
pub(in super::super) fn read_chunk(req: &Value, root: &str) -> Result<Value, FilesErr> {
    use std::io::{Read, Seek, SeekFrom};
    let raw = req["path"].as_str().unwrap_or(".");
    let offset = req["offset"].as_u64().unwrap_or(0);
    let limit = req["limit"].as_u64().unwrap_or(CHUNK_LIMIT).min(CHUNK_LIMIT);
    let (_canonical_root, target) = resolve_scoped_path(root, raw)?;
    let meta = std::fs::metadata(&target).map_err(|e| describe_files_io_error(&e))?;
    if !meta.is_file() {
        return Err(refused(
            "files_not_regular",
            "This isn't a regular file.",
        ));
    }
    let size = meta.len();
    let mut bytes = Vec::new();
    if offset < size && limit > 0 {
        let mut file = std::fs::File::open(&target).map_err(|e| describe_files_io_error(&e))?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| describe_files_io_error(&e))?;
        file.take(limit)
            .read_to_end(&mut bytes)
            .map_err(|e| describe_files_io_error(&e))?;
    }
    let end = offset + bytes.len() as u64;
    Ok(json!({
        "path": raw,
        "offset": offset,
        "size": size,
        "content": encode_base64(&bytes),
        "eof": end >= size,
    }))
}

/// `oopbot_files_upload_chunk`: one sequential chunk of an upload into
/// folder `path` under `name`. Chunks append to a temp file in that
/// folder (`.oopbot-upload-<id>.tmp`, the id client-chosen and
/// validated); `offset` must equal the temp's current size, so a lost
/// or replayed chunk is refused instead of corrupting the file. The
/// `final` chunk renames the temp onto the target without overwriting —
/// an existing target refuses at the first chunk and again atomically
/// at the rename. `abort` removes the temp. Past [UPLOAD_LIMIT] the
/// upload refuses and its temp is removed.
pub(in super::super) fn upload_chunk(req: &Value, root: &str) -> Result<Value, FilesErr> {
    use std::io::Write;
    let parent_raw = req["path"].as_str().unwrap_or(".");
    let name = req["name"].as_str().unwrap_or("").trim();
    if !valid_entry_name(name) {
        return Err(refused(
            "files_name_invalid",
            "Names cannot be empty, contain / or be . or ..",
        ));
    }
    let upload_id = req["uploadId"].as_str().unwrap_or("");
    if upload_id.is_empty()
        || upload_id.len() > 64
        || !upload_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(refused("files_upload_refused", "That upload is not valid."));
    }
    let (_canonical_root, parent) = resolve_scoped_path(root, parent_raw)?;
    if !parent.is_dir() {
        return Err(refused("not_a_folder", "This isn't a folder."));
    }
    let temp = parent.join(format!(".oopbot-upload-{upload_id}.tmp"));
    if req["abort"].as_bool() == Some(true) {
        let _ = std::fs::remove_file(&temp);
        return Ok(json!({ "path": rel_join(parent_raw, name), "aborted": true }));
    }
    let target = parent.join(name);
    if std::fs::symlink_metadata(&target).is_ok() {
        let _ = std::fs::remove_file(&temp);
        return Err(name_taken_err(name));
    }
    let offset = req["offset"].as_u64().unwrap_or(0);
    let bytes = decode_base64(req["content"].as_str().unwrap_or(""))
        .ok_or_else(|| refused("files_upload_refused", "That upload chunk is not valid."))?;
    if bytes.len() as u64 > CHUNK_LIMIT {
        return Err(refused(
            "files_upload_refused",
            "That upload chunk is too large.",
        ));
    }
    if offset + bytes.len() as u64 > UPLOAD_LIMIT {
        let _ = std::fs::remove_file(&temp);
        return Err(refused(
            "files_upload_too_large",
            "Uploads are limited to 32 MiB.",
        ));
    }
    let current = std::fs::metadata(&temp).map(|m| m.len()).unwrap_or(0);
    if offset != current {
        return Err(refused(
            "files_upload_refused",
            "That upload chunk is out of order.",
        ));
    }
    let is_final = req["final"].as_bool() == Some(true);
    if bytes.is_empty() && !is_final {
        // An empty non-final chunk makes no progress: a client answering EOF
        // with empty reads would ack-loop at 100% forever (the v0.5.34 hang).
        // Refusing breaks that loop; its abort then removes the temp. The
        // empty final chunk stays valid — it lands an empty file.
        return Err(refused(
            "files_upload_refused",
            "That upload chunk is empty but not final.",
        ));
    }
    let appended = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(offset == 0)
            .append(offset > 0)
            .open(&temp)?;
        file.write_all(&bytes)?;
        // Sync once, on the final chunk before the rename: fsync per chunk
        // capped uploads at disk-flush speed, and the temp+rename landing
        // stays atomic — a crash mid-upload only orphans the temp.
        if is_final {
            file.sync_all()?;
        }
        Ok(())
    })();
    if let Err(e) = appended {
        return Err(describe_files_io_error(&e));
    }
    let received = offset + bytes.len() as u64;
    if !is_final {
        return Ok(json!({ "path": rel_join(parent_raw, name), "received": received }));
    }
    // An empty upload never created its temp; create it so the rename
    // lands a real empty file.
    if !temp.exists() {
        std::fs::File::create(&temp).map_err(|e| describe_files_io_error(&e))?;
    }
    match rename_noreplace(&temp, &target) {
        Ok(()) => Ok(json!({
            "path": rel_join(parent_raw, name),
            "received": received,
            "done": true,
        })),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = std::fs::remove_file(&temp);
            Err(name_taken_err(name))
        }
        Err(e) => Err(describe_files_io_error(&e)),
    }
}
