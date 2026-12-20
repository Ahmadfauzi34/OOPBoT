//! Tahap 2 file-manager operations: trash/restore/purge and move/copy.
//!
//! Unlike rename (which refuses a symlink), these move the link itself and
//! never follow it: a folder holding a symlink out of the root trashes,
//! moves, copies, and purges without touching the link's target. Every
//! source is resolved lexically under the canonical root with its parent
//! canonicalized inside the root, so an intermediate symlink out of the
//! root is refused while the entry itself may be a link. Overwrite is
//! refused atomically where the platform allows (renameat2
//! RENAME_NOREPLACE via `rename_noreplace`, `create_new` for copies).

use super::browse_files::{
    describe_files_io_error, is_safe_relative_subpath, name_taken_err, rel_join, rename_noreplace,
    resolve_scoped_path, FilesErr,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn refused(code: &'static str, msg: &str) -> FilesErr {
    FilesErr::simple(code, code, msg.to_string())
}

fn outside() -> FilesErr {
    refused("outside_workspace", "That path is outside the workspace.")
}

/// The canonical root, refusing an empty/relative root exactly as
/// `resolve_scoped_path` does.
fn canonical_root(root: &str) -> Result<PathBuf, FilesErr> {
    let root_path = Path::new(root);
    if root.trim().is_empty() || !root_path.is_absolute() {
        return Err(refused(
            "outside_workspace",
            "Workspace root must be an absolute path.",
        ));
    }
    std::fs::canonicalize(root_path).map_err(|e| describe_files_io_error(&e))
}

/// [raw] as a lexical path under [canonical_root]: safe relative spelling,
/// not the root itself, and its parent canonicalizes inside the root (an
/// intermediate symlink out is refused). The entry itself may be a symlink
/// to anywhere; callers operate on the link, never its target.
fn lexical_entry(canonical_root: &Path, raw: &str) -> Result<PathBuf, FilesErr> {
    if raw == "." || raw.is_empty() || !is_safe_relative_subpath(raw) {
        return Err(outside());
    }
    let lexical = canonical_root.join(raw.replace('\\', "/"));
    let parent = lexical.parent().ok_or_else(outside)?;
    let canon_parent = std::fs::canonicalize(parent).map_err(|e| describe_files_io_error(&e))?;
    if !canon_parent.starts_with(canonical_root) {
        return Err(outside());
    }
    Ok(lexical)
}

fn entry_name(raw: &str) -> &str {
    raw.trim_end_matches('/').rsplit('/').next().unwrap_or(raw)
}

fn is_trash_path(raw: &str) -> bool {
    let raw = raw.trim_start_matches("./");
    raw == ".oopbot-trash" || raw.starts_with(".oopbot-trash/")
}

/// Where a root's trash lives: home's own `.oopbot-trash/`, and a
/// workspace's under home per workspace hash — outside the repo, so it
/// never appears in git status or Changes.
fn trash_dir(root: &str, kind: &str, home: &str) -> Result<PathBuf, FilesErr> {
    let home_path = Path::new(home);
    if home.trim().is_empty() || !home_path.is_absolute() {
        return Err(refused(
            "outside_workspace",
            "Termux home is not available for trash.",
        ));
    }
    let base = home_path.join(".oopbot-trash");
    if kind == "home" {
        return Ok(base.join("home"));
    }
    let canonical = canonical_root(root)?;
    // FNV-1a over the canonical workspace path: stable per workspace,
    // no dependency, and only a directory name — not a security boundary.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in canonical.to_string_lossy().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    Ok(base.join("workspaces").join(format!("{hash:016x}")))
}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// Moves [from] to [to] without overwriting; across filesystems (EXDEV)
/// copies recursively — links recreated, never followed — then removes
/// the source. A failed copy removes its partial target.
fn move_noreplace(from: &Path, to: &Path) -> Result<(), FilesErr> {
    match rename_noreplace(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(18) => {
            // EXDEV: trash or destination on another filesystem.
            copy_recursive(from, to)?;
            remove_recursive(from).map_err(|e| describe_files_io_error(&e))
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            Err(name_taken_err(&to.file_name().unwrap_or_default().to_string_lossy()))
        }
        Err(e) => Err(describe_files_io_error(&e)),
    }
}

/// Copies [from] to [to], refusing an existing target in any form.
/// Symlinks are recreated as links; a partial copy is removed on failure.
fn copy_recursive(from: &Path, to: &Path) -> Result<(), FilesErr> {
    let meta = std::fs::symlink_metadata(from).map_err(|e| describe_files_io_error(&e))?;
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(from).map_err(|e| describe_files_io_error(&e))?;
        #[cfg(unix)]
        {
            if std::fs::symlink_metadata(to).is_ok() {
                return Err(name_taken_err(&to.file_name().unwrap_or_default().to_string_lossy()));
            }
            return std::os::unix::fs::symlink(&target, to)
                .map_err(|e| describe_files_io_error(&e));
        }
        #[cfg(not(unix))]
        {
            let _ = target;
            return Err(refused("files_link_refused", "Links can't be copied here."));
        }
    }
    if meta.is_dir() {
        std::fs::create_dir(to).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                name_taken_err(&to.file_name().unwrap_or_default().to_string_lossy())
            } else {
                describe_files_io_error(&e)
            }
        })?;
        let result = (|| {
            for entry in std::fs::read_dir(from).map_err(|e| describe_files_io_error(&e))? {
                let entry = entry.map_err(|e| describe_files_io_error(&e))?;
                copy_recursive(&entry.path(), &to.join(entry.file_name()))?;
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = remove_recursive(to);
        }
        return result;
    }
    // create_new: an existing entry, symlink included, is never overwritten.
    let mut src = std::fs::File::open(from).map_err(|e| describe_files_io_error(&e))?;
    let mut dst = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                name_taken_err(&to.file_name().unwrap_or_default().to_string_lossy())
            } else {
                describe_files_io_error(&e)
            }
        })?;
    let result = std::io::copy(&mut src, &mut dst)
        .and_then(|_| dst.set_permissions(meta.permissions()))
        .map_err(|e| describe_files_io_error(&e));
    if result.is_err() {
        drop(dst);
        let _ = std::fs::remove_file(to);
    }
    result
}

/// Removes [path] recursively; a symlink is removed as a link, its target
/// untouched (`remove_dir_all` does not follow links).
fn remove_recursive(path: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

fn result_ok(path: &str) -> Value {
    json!({ "path": path, "ok": true })
}

fn result_err(path: &str, ferr: &FilesErr) -> Value {
    json!({
        "path": path,
        "ok": false,
        "error": ferr.msg,
        "errorI18n": ferr.i18n,
        "errorCode": ferr.code,
    })
}

fn paths_of(req: &Value) -> Vec<String> {
    req["paths"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// `oopbot_files_trash`: each path moves into the root's trash under a
/// unique timestamped id with a JSON sidecar recording its origin.
/// Per-entry results: one failure never stops the batch.
pub(super) fn trash(req: &Value, root: &str, kind: &str, home: &str) -> Value {
    let paths = paths_of(req);
    let prepared = canonical_root(root).and_then(|canonical| {
        let dir = trash_dir(root, kind, home)?;
        std::fs::create_dir_all(dir.join("files")).map_err(|e| describe_files_io_error(&e))?;
        std::fs::create_dir_all(dir.join("meta")).map_err(|e| describe_files_io_error(&e))?;
        Ok((canonical, dir))
    });
    let (canonical, dir) = match prepared {
        Ok(pair) => pair,
        Err(ferr) => {
            return json!({
                "results": paths.iter().map(|p| result_err(p, &ferr)).collect::<Vec<_>>()
            })
        }
    };
    let mut results = Vec::new();
    for (index, raw) in paths.iter().enumerate() {
        results.push(trash_one(&canonical, &dir, kind, raw, index));
    }
    json!({ "results": results })
}

fn trash_one(canonical: &Path, dir: &Path, kind: &str, raw: &str, index: usize) -> Value {
    if kind == "home" && is_trash_path(raw) {
        return result_err(raw, &refused("files_trash_refused", "The trash can't be trashed."));
    }
    let source = match lexical_entry(canonical, raw) {
        Ok(path) => path,
        Err(ferr) => return result_err(raw, &ferr),
    };
    let meta = match std::fs::symlink_metadata(&source) {
        Ok(meta) => meta,
        Err(e) => return result_err(raw, &describe_files_io_error(&e)),
    };
    // Reserve a unique id by creating its sidecar with create_new first,
    // so two entries in one batch (or two batches) never share an id.
    let deleted_at = now_millis();
    let mut attempt = 0u32;
    let (id, sidecar) = loop {
        let id = format!("{deleted_at}-{}-{index}-{attempt}", std::process::id());
        let sidecar = dir.join("meta").join(format!("{id}.json"));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&sidecar) {
            Ok(_) => break (id, sidecar),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => attempt += 1,
            Err(e) => return result_err(raw, &describe_files_io_error(&e)),
        }
    };
    let record = json!({
        "id": id,
        "name": entry_name(raw),
        "originalPath": raw,
        "rootKind": kind,
        "isDirectory": meta.is_dir() && !meta.file_type().is_symlink(),
        "deletedAt": deleted_at as u64,
    });
    if let Err(e) = std::fs::write(&sidecar, record.to_string()) {
        let _ = std::fs::remove_file(&sidecar);
        return result_err(raw, &describe_files_io_error(&e));
    }
    match move_noreplace(&source, &dir.join("files").join(&id)) {
        Ok(()) => json!({ "path": raw, "ok": true, "trashId": id }),
        Err(ferr) => {
            let _ = std::fs::remove_file(&sidecar);
            result_err(raw, &ferr)
        }
    }
}

fn read_records(dir: &Path) -> Vec<Value> {
    let mut records = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir.join("meta")) {
        for entry in entries.flatten() {
            if let Ok(text) = std::fs::read_to_string(entry.path()) {
                if let Ok(record) = serde_json::from_str::<Value>(&text) {
                    if record["id"].as_str().is_some_and(valid_trash_id) {
                        records.push(record);
                    }
                }
            }
        }
    }
    records.sort_by_key(|r| std::cmp::Reverse(r["deletedAt"].as_u64().unwrap_or(0)));
    records
}

fn valid_trash_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// `oopbot_files_trash_list`: the root's trash entries, newest first.
pub(super) fn trash_list(root: &str, kind: &str, home: &str) -> Result<Value, FilesErr> {
    let dir = trash_dir(root, kind, home)?;
    let entries: Vec<Value> = read_records(&dir)
        .into_iter()
        .map(|record| {
            json!({
                "id": record["id"],
                "name": record["name"],
                "originalPath": record["originalPath"],
                "isDirectory": record["isDirectory"],
                "deletedAt": record["deletedAt"],
            })
        })
        .collect();
    Ok(json!({ "entries": entries }))
}

/// `oopbot_files_restore`: each id moves back to its recorded origin.
/// An occupied origin is a per-entry conflict, never an overwrite.
pub(super) fn restore(req: &Value, root: &str, kind: &str, home: &str) -> Value {
    let ids: Vec<String> = req["ids"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let prepared = canonical_root(root).and_then(|canonical| {
        trash_dir(root, kind, home).map(|dir| (canonical, dir))
    });
    let (canonical, dir) = match prepared {
        Ok(pair) => pair,
        Err(ferr) => {
            return json!({
                "results": ids.iter().map(|id| result_err(id, &ferr)).collect::<Vec<_>>()
            })
        }
    };
    let records = read_records(&dir);
    let mut results = Vec::new();
    for id in &ids {
        results.push(restore_one(&canonical, &dir, kind, &records, id));
    }
    json!({ "results": results })
}

fn restore_one(canonical: &Path, dir: &Path, kind: &str, records: &[Value], id: &str) -> Value {
    if !valid_trash_id(id) {
        return result_err(id, &refused("files_trash_refused", "That trash entry is not valid."));
    }
    let Some(record) = records.iter().find(|r| r["id"].as_str() == Some(id)) else {
        return result_err(id, &refused("files_gone", "This trash entry no longer exists."));
    };
    let original = record["originalPath"].as_str().unwrap_or("");
    if kind == "home" && is_trash_path(original) {
        return result_err(id, &refused("files_trash_refused", "That origin is inside the trash."));
    }
    // The origin's parent may have been trashed or deleted meanwhile:
    // recreate it inside the root, then judge the entry lexically.
    if let Some((parent, _)) = original.rsplit_once('/') {
        if is_safe_relative_subpath(parent) {
            let _ = std::fs::create_dir_all(canonical.join(parent.replace('\\', "/")));
        }
    }
    let dest = match lexical_entry(canonical, original) {
        Ok(path) => path,
        Err(ferr) => return result_err(id, &ferr),
    };
    if std::fs::symlink_metadata(&dest).is_ok() {
        return result_err(id, &name_taken_err(entry_name(original)));
    }
    match move_noreplace(&dir.join("files").join(id), &dest) {
        Ok(()) => {
            let _ = std::fs::remove_file(dir.join("meta").join(format!("{id}.json")));
            json!({ "path": id, "ok": true, "restoredPath": original })
        }
        Err(ferr) => result_err(id, &ferr),
    }
}

/// `oopbot_files_purge`: permanent removal from trash — the named ids, or
/// every entry with `all`. Per-entry results.
pub(super) fn purge(req: &Value, root: &str, kind: &str, home: &str) -> Value {
    let dir = match trash_dir(root, kind, home) {
        Ok(dir) => dir,
        Err(ferr) => return json!({ "results": [result_err("", &ferr)] }),
    };
    let ids: Vec<String> = if req["all"].as_bool() == Some(true) {
        read_records(&dir)
            .iter()
            .filter_map(|r| r["id"].as_str().map(str::to_string))
            .collect()
    } else {
        req["ids"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut results = Vec::new();
    for id in &ids {
        if !valid_trash_id(id) {
            results.push(result_err(
                id,
                &refused("files_trash_refused", "That trash entry is not valid."),
            ));
            continue;
        }
        let entry = dir.join("files").join(id);
        let removed = if std::fs::symlink_metadata(&entry).is_ok() {
            remove_recursive(&entry).map_err(|e| describe_files_io_error(&e))
        } else {
            Ok(())
        };
        match removed {
            Ok(()) => {
                let _ = std::fs::remove_file(dir.join("meta").join(format!("{id}.json")));
                results.push(result_ok(id));
            }
            Err(ferr) => results.push(result_err(id, &ferr)),
        }
    }
    json!({ "results": results })
}

/// `oopbot_files_move` / `oopbot_files_copy`: each path into folder
/// `dest` of the same root, refusing overwrite and a move/copy into the
/// entry's own descendant. Cross-root paste never reaches here: the
/// client holds one root's clipboard and the request names one root.
pub(super) fn transfer(req: &Value, root: &str, kind: &str, copy: bool) -> Value {
    let paths = paths_of(req);
    let dest_raw = req["dest"].as_str().unwrap_or(".");
    let prepared = canonical_root(root).and_then(|canonical| {
        let (_, dest) = resolve_scoped_path(root, dest_raw)?;
        if !dest.is_dir() {
            return Err(refused("not_a_folder", "This isn't a folder."));
        }
        Ok((canonical, dest))
    });
    let (canonical, dest) = match prepared {
        Ok(pair) => pair,
        Err(ferr) => {
            return json!({
                "results": paths.iter().map(|p| result_err(p, &ferr)).collect::<Vec<_>>()
            })
        }
    };
    let mut results = Vec::new();
    for raw in &paths {
        results.push(transfer_one(&canonical, &dest, dest_raw, kind, raw, copy));
    }
    json!({ "results": results })
}

fn transfer_one(
    canonical: &Path,
    dest: &Path,
    dest_raw: &str,
    kind: &str,
    raw: &str,
    copy: bool,
) -> Value {
    if kind == "home" && (is_trash_path(raw) || is_trash_path(dest_raw)) {
        return result_err(raw, &refused("files_trash_refused", "The trash is managed from Trash."));
    }
    // Into itself or its own descendant, judged on the spelled paths.
    let raw_norm = raw.trim_end_matches('/');
    let dest_norm = dest_raw.trim_end_matches('/');
    if dest_norm == raw_norm || dest_norm.starts_with(&format!("{raw_norm}/")) {
        return result_err(
            raw,
            &refused(
                "files_into_itself",
                "A folder can't be moved or copied into itself.",
            ),
        );
    }
    let source = match lexical_entry(canonical, raw) {
        Ok(path) => path,
        Err(ferr) => return result_err(raw, &ferr),
    };
    if std::fs::symlink_metadata(&source).is_err() {
        return result_err(raw, &refused("files_gone", "This file or folder no longer exists."));
    }
    let target = dest.join(entry_name(raw));
    if std::fs::symlink_metadata(&target).is_ok() {
        return result_err(raw, &name_taken_err(entry_name(raw)));
    }
    let done = if copy {
        copy_recursive(&source, &target)
    } else {
        move_noreplace(&source, &target)
    };
    match done {
        Ok(()) => json!({
            "path": raw,
            "ok": true,
            "destPath": rel_join(dest_raw, entry_name(raw)),
        }),
        Err(ferr) => result_err(raw, &ferr),
    }
}
