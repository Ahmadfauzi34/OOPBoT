//! Trash family: trash, list, restore, and purge.

use super::common::{
    canonical_root, effective_path, entry_name, is_trash_path, lexical_entry, move_noreplace,
    now_millis, outside, paths_of, refused, remove_recursive, result_err, result_ok,
    touches_trash, trash_base, trash_dir,
};
use super::super::browse_files::{
    describe_files_io_error, is_safe_relative_subpath, name_taken_err, FilesErr,
};
use serde_json::{json, Value};
use std::path::Path;

/// `oopbot_files_trash`: each path moves into the root's trash under a
/// unique timestamped id with a JSON sidecar recording its origin.
/// Per-entry results: one failure never stops the batch.
pub(in super::super) fn trash(req: &Value, root: &str, kind: &str, home: &str) -> Value {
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
pub(in super::super) fn trash_list(root: &str, kind: &str, home: &str) -> Result<Value, FilesErr> {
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
pub(in super::super) fn restore(req: &Value, root: &str, kind: &str, home: &str) -> Value {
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
pub(in super::super) fn purge(req: &Value, root: &str, kind: &str, home: &str) -> Value {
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
