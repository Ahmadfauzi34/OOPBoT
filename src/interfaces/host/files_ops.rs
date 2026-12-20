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
    decode_base64, describe_files_io_error, encode_base64, is_safe_relative_subpath,
    name_taken_err, rel_join, rename_noreplace, resolve_scoped_path, valid_entry_name, FilesErr,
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

/// The trash area itself (`$HOME/.oopbot-trash`), canonicalized where it
/// exists. When the workspace is home (or an ancestor of home) the trash
/// sits inside the root, so the guard must judge by this location, not
/// by root kind or spelling: an alias symlink into the trash is the
/// trash all the same.
fn trash_base(home: &str) -> Option<PathBuf> {
    let home_path = Path::new(home);
    if home.trim().is_empty() || !home_path.is_absolute() {
        return None;
    }
    let base = std::fs::canonicalize(home_path)
        .unwrap_or_else(|_| home_path.to_path_buf())
        .join(".oopbot-trash");
    Some(std::fs::canonicalize(&base).unwrap_or(base))
}

/// [lexical]'s effective location: parent canonicalized (intermediate
/// symlinks resolved), final component kept as the entry itself, so a
/// symlink entry is judged by where the link sits, not its target.
fn effective_path(lexical: &Path) -> PathBuf {
    match (lexical.parent(), lexical.file_name()) {
        (Some(parent), Some(name)) => std::fs::canonicalize(parent)
            .unwrap_or_else(|_| parent.to_path_buf())
            .join(name),
        _ => lexical.to_path_buf(),
    }
}

/// Whether operating on [effective] would touch the trash area: inside
/// it, the area itself, or an ancestor holding it.
fn touches_trash(effective: &Path, base: Option<&Path>) -> bool {
    base.is_some_and(|base| effective.starts_with(base) || base.starts_with(effective))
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
    if kind == "home" || kind == "shared" {
        // Shared storage's trash also lives under home, never on /sdcard
        // itself, where other apps would see (and could clear) it.
        return Ok(base.join(kind));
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
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(name_taken_err(
            &to.file_name().unwrap_or_default().to_string_lossy(),
        )),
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
                return Err(name_taken_err(
                    &to.file_name().unwrap_or_default().to_string_lossy(),
                ));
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
    if !meta.is_file() {
        // FIFO/socket/device: opening a FIFO blocks until a writer
        // appears, hanging the sequential files loop. Refuse outright.
        return Err(refused(
            "files_special_refused",
            "Special files like FIFOs can't be copied.",
        ));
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
    let base = trash_base(home);
    let mut results = Vec::new();
    for (index, raw) in paths.iter().enumerate() {
        results.push(trash_one(
            &canonical,
            &dir,
            base.as_deref(),
            kind,
            raw,
            index,
        ));
    }
    json!({ "results": results })
}

fn trash_one(
    canonical: &Path,
    dir: &Path,
    base: Option<&Path>,
    kind: &str,
    raw: &str,
    index: usize,
) -> Value {
    let source = match lexical_entry(canonical, raw) {
        Ok(path) => path,
        Err(ferr) => return result_err(raw, &ferr),
    };
    if touches_trash(&effective_path(&source), base) {
        return result_err(
            raw,
            &refused("files_trash_refused", "The trash can't be trashed."),
        );
    }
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
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&sidecar)
        {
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
    let prepared = canonical_root(root)
        .and_then(|canonical| trash_dir(root, kind, home).map(|dir| (canonical, dir)));
    let (canonical, dir) = match prepared {
        Ok(pair) => pair,
        Err(ferr) => {
            return json!({
                "results": ids.iter().map(|id| result_err(id, &ferr)).collect::<Vec<_>>()
            })
        }
    };
    let records = read_records(&dir);
    let base = trash_base(home);
    let mut results = Vec::new();
    for id in &ids {
        results.push(restore_one(&canonical, &dir, base.as_deref(), &records, id));
    }
    json!({ "results": results })
}

/// Recreates [parent] under [canonical] one level at a time, refusing
/// before creating anything when an existing level is a symlink or
/// canonicalizes outside the root — `create_dir_all` on a parent whose
/// component was swapped for a symlink out would create directories
/// outside the root before any later check could refuse.
fn ensure_parent(canonical: &Path, parent: &str) -> Result<(), FilesErr> {
    if !is_safe_relative_subpath(parent) {
        return Err(outside());
    }
    let mut current = canonical.to_path_buf();
    for component in parent.replace('\\', "/").split('/') {
        if component.is_empty() || component == "." {
            continue;
        }
        current.push(component);
        match std::fs::symlink_metadata(&current) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(outside());
                }
            }
            Err(_) => {
                std::fs::create_dir(&current).map_err(|e| describe_files_io_error(&e))?;
            }
        }
        let canon = std::fs::canonicalize(&current).map_err(|e| describe_files_io_error(&e))?;
        if !canon.starts_with(canonical) {
            return Err(outside());
        }
        current = canon;
    }
    Ok(())
}

fn restore_one(
    canonical: &Path,
    dir: &Path,
    base: Option<&Path>,
    records: &[Value],
    id: &str,
) -> Value {
    if !valid_trash_id(id) {
        return result_err(
            id,
            &refused("files_trash_refused", "That trash entry is not valid."),
        );
    }
    let Some(record) = records.iter().find(|r| r["id"].as_str() == Some(id)) else {
        return result_err(
            id,
            &refused("files_gone", "This trash entry no longer exists."),
        );
    };
    let original = record["originalPath"].as_str().unwrap_or("");
    if is_trash_path(original) {
        return result_err(
            id,
            &refused("files_trash_refused", "That origin is inside the trash."),
        );
    }
    // The origin's parent may have been trashed or deleted meanwhile:
    // recreate it level by level inside the root (never through a
    // symlink out), then judge the entry lexically.
    if let Some((parent, _)) = original.rsplit_once('/') {
        if let Err(ferr) = ensure_parent(canonical, parent) {
            return result_err(id, &ferr);
        }
    }
    let dest = match lexical_entry(canonical, original) {
        Ok(path) => path,
        Err(ferr) => return result_err(id, &ferr),
    };
    if touches_trash(&effective_path(&dest), base) {
        return result_err(
            id,
            &refused("files_trash_refused", "That origin is inside the trash."),
        );
    }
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
pub(super) fn transfer(req: &Value, root: &str, _kind: &str, home: &str, copy: bool) -> Value {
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
    let base = trash_base(home);
    let mut results = Vec::new();
    for raw in &paths {
        results.push(transfer_one(
            &canonical,
            &dest,
            dest_raw,
            base.as_deref(),
            raw,
            copy,
        ));
    }
    json!({ "results": results })
}

fn transfer_one(
    canonical: &Path,
    dest: &Path,
    dest_raw: &str,
    base: Option<&Path>,
    raw: &str,
    copy: bool,
) -> Value {
    let source = match lexical_entry(canonical, raw) {
        Ok(path) => path,
        Err(ferr) => return result_err(raw, &ferr),
    };
    let Ok(meta) = std::fs::symlink_metadata(&source) else {
        return result_err(
            raw,
            &refused("files_gone", "This file or folder no longer exists."),
        );
    };
    if touches_trash(&effective_path(&source), base)
        || base.is_some_and(|base| dest.starts_with(base))
    {
        return result_err(
            raw,
            &refused("files_trash_refused", "The trash is managed from Trash."),
        );
    }
    // Into itself or its own descendant, judged canonically: dest is
    // already canonical (resolve_scoped_path), so a `./a/b` spelling or
    // an alias symlink into the source cannot slip past the spelling.
    // A symlink source moves as a link, so only a real folder recurses.
    if meta.is_dir() && !meta.file_type().is_symlink() {
        if let Ok(canon_source) = std::fs::canonicalize(&source) {
            if dest.starts_with(&canon_source) {
                return result_err(
                    raw,
                    &refused(
                        "files_into_itself",
                        "A folder can't be moved or copied into itself.",
                    ),
                );
            }
        }
    }
    let target = dest.join(entry_name(raw));
    // Cut, then paste back into the folder it already sits in (the
    // clipboard bar pastes at the top): the target IS the source, judged
    // by effective location so an alias parent spelling counts too.
    // That is a no-op success, not a name collision with itself. Copy
    // onto itself still refuses below.
    if !copy && effective_path(&source) == target {
        return json!({
            "path": raw,
            "ok": true,
            "destPath": rel_join(dest_raw, entry_name(raw)),
        });
    }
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
pub(super) fn write_file(req: &Value, root: &str) -> Result<Value, FilesErr> {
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
    if !force && req["baseHash"].as_str() != Some(super::git::sha256_hex(&current).as_str()) {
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
        "hash": super::git::sha256_hex(content.as_bytes()),
    }))
}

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
pub(super) fn read_chunk(req: &Value, root: &str) -> Result<Value, FilesErr> {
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
pub(super) fn upload_chunk(req: &Value, root: &str) -> Result<Value, FilesErr> {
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

/// Search bounds (grill condition 8): at most this many results, entries
/// visited, and wall time per search; hitting any bound answers with
/// `truncated: true` rather than walking a huge tree to the end.
const SEARCH_RESULT_CAP: usize = 200;
const SEARCH_VISIT_CAP: usize = 20_000;
const SEARCH_BUDGET: std::time::Duration = std::time::Duration::from_secs(5);
const SEARCH_CONTENT_LIMIT: u64 = 2 * 1024 * 1024;

pub(super) struct SearchLimits {
    pub(super) results: usize,
    pub(super) visits: usize,
    pub(super) budget: std::time::Duration,
}

/// `oopbot_files_search`: name or content substring search under the root,
/// case-insensitive. The walk never follows a symlink out of the root
/// (such entries are skipped whole, as in listings), never descends into
/// a symlinked folder, and skips the trash area. Content mode reads only
/// regular text files up to [SEARCH_CONTENT_LIMIT] — binary, special, and
/// linked files are skipped, never opened. Results are root-relative
/// paths with kind, plus the first matching line in content mode.
pub(super) fn search(req: &Value, root: &str) -> Result<Value, FilesErr> {
    search_with_limits(
        req,
        root,
        SearchLimits {
            results: SEARCH_RESULT_CAP,
            visits: SEARCH_VISIT_CAP,
            budget: SEARCH_BUDGET,
        },
    )
}

pub(super) fn search_with_limits(
    req: &Value,
    root: &str,
    limits: SearchLimits,
) -> Result<Value, FilesErr> {
    let query = req["query"].as_str().unwrap_or("").trim().to_lowercase();
    let mode = req["mode"].as_str().unwrap_or("name");
    if mode != "name" && mode != "content" || query.chars().count() > 200 {
        return Err(refused("files_search_refused", "That search is not valid."));
    }
    let canonical = canonical_root(root)?;
    let mut results: Vec<Value> = Vec::new();
    let mut truncated = false;
    if query.is_empty() {
        return Ok(json!({ "results": results, "truncated": false }));
    }
    let deadline = std::time::Instant::now() + limits.budget;
    let mut visits = 0usize;
    // (absolute dir, root-relative dir) still to walk; root itself is ".".
    let mut stack: Vec<(PathBuf, String)> = vec![(canonical.clone(), ".".to_string())];
    'walk: while let Some((dir, rel_dir)) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        // The caps bind while iterating: one flat folder of hundreds of
        // thousands is never collected and sorted whole before the first
        // visit is counted. Only the entries the caps still allow are kept.
        let mut entries: Vec<_> = Vec::new();
        let mut capped = false;
        for entry in read.flatten() {
            if visits + entries.len() >= limits.visits {
                capped = true;
                break;
            }
            entries.push(entry);
            if entries.len() % 1024 == 0 && std::time::Instant::now() >= deadline {
                capped = true;
                break;
            }
        }
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            visits += 1;
            if visits > limits.visits || std::time::Instant::now() >= deadline {
                truncated = true;
                break 'walk;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if rel_dir == "." && name == ".oopbot-trash" {
                continue;
            }
            let path = entry.path();
            let rel = rel_join(&rel_dir, &name);
            let Ok(link_meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let is_link = link_meta.file_type().is_symlink();
            // A link out of the root is skipped whole, as in listings; a
            // broken link has no target to judge and is skipped too.
            let target_meta = if is_link {
                match std::fs::canonicalize(&path) {
                    Ok(canon) if canon.starts_with(&canonical) => std::fs::metadata(&canon).ok(),
                    _ => continue,
                }
            } else {
                Some(link_meta.clone())
            };
            let is_dir = target_meta.as_ref().is_some_and(|m| m.is_dir());
            if is_dir && !is_link {
                stack.push((path.clone(), rel.clone()));
            }
            if mode == "name" {
                if name.to_lowercase().contains(&query) {
                    results.push(json!({
                        "name": name,
                        "path": rel,
                        "kind": if is_dir { "directory" } else { "file" },
                    }));
                }
            } else if !is_dir && !is_link {
                if let Some(hit) = content_hit(&path, &link_meta, &query) {
                    results.push(json!({
                        "name": name,
                        "path": rel,
                        "kind": "file",
                        "line": hit.0,
                        "snippet": hit.1,
                    }));
                }
            }
            if results.len() >= limits.results {
                truncated = true;
                break 'walk;
            }
        }
        if capped {
            truncated = true;
            break 'walk;
        }
    }
    results.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    Ok(json!({ "results": results, "truncated": truncated }))
}

/// The first line of [path] containing [query] (already lowercased), as
/// (1-based line, trimmed snippet), or None when the file is not a regular
/// text file within the content bound or holds no match.
fn content_hit(path: &Path, meta: &std::fs::Metadata, query: &str) -> Option<(usize, String)> {
    if !meta.is_file() || meta.len() > SEARCH_CONTENT_LIMIT {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if !super::browse_files::is_probably_text(&bytes) {
        return None;
    }
    let text = String::from_utf8_lossy(&bytes);
    for (index, line) in text.lines().enumerate() {
        if line.to_lowercase().contains(query) {
            let snippet: String = line.trim().chars().take(120).collect();
            return Some((index + 1, snippet));
        }
    }
    None
}
