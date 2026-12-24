//! Shared helpers for the file-manager operation families: scoped-entry
//! resolution, trash-area guards, no-overwrite move/copy primitives, and
//! per-entry result shaping.

use super::super::browse_files::{
    describe_files_io_error, is_safe_relative_subpath, name_taken_err, rename_noreplace, FilesErr,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn refused(code: &'static str, msg: &str) -> FilesErr {
    FilesErr::simple(code, code, msg.to_string())
}

pub(super) fn outside() -> FilesErr {
    refused("outside_workspace", "That path is outside the workspace.")
}

/// The canonical root, refusing an empty/relative root exactly as
/// `resolve_scoped_path` does.
pub(super) fn canonical_root(root: &str) -> Result<PathBuf, FilesErr> {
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
pub(super) fn lexical_entry(canonical_root: &Path, raw: &str) -> Result<PathBuf, FilesErr> {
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

pub(super) fn entry_name(raw: &str) -> &str {
    raw.trim_end_matches('/').rsplit('/').next().unwrap_or(raw)
}

pub(super) fn is_trash_path(raw: &str) -> bool {
    let raw = raw.trim_start_matches("./");
    raw == ".oopbot-trash" || raw.starts_with(".oopbot-trash/")
}

/// The trash area itself (`$HOME/.oopbot-trash`), canonicalized where it
/// exists. When the workspace is home (or an ancestor of home) the trash
/// sits inside the root, so the guard must judge by this location, not
/// by root kind or spelling: an alias symlink into the trash is the
/// trash all the same.
pub(super) fn trash_base(home: &str) -> Option<PathBuf> {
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
pub(super) fn effective_path(lexical: &Path) -> PathBuf {
    match (lexical.parent(), lexical.file_name()) {
        (Some(parent), Some(name)) => std::fs::canonicalize(parent)
            .unwrap_or_else(|_| parent.to_path_buf())
            .join(name),
        _ => lexical.to_path_buf(),
    }
}

/// Whether operating on [effective] would touch the trash area: inside
/// it, the area itself, or an ancestor holding it.
pub(super) fn touches_trash(effective: &Path, base: Option<&Path>) -> bool {
    base.is_some_and(|base| effective.starts_with(base) || base.starts_with(effective))
}

/// Where a root's trash lives: home's own `.oopbot-trash/`, and a
/// workspace's under home per workspace hash — outside the repo, so it
/// never appears in git status or Changes.
pub(super) fn trash_dir(root: &str, kind: &str, home: &str) -> Result<PathBuf, FilesErr> {
    let home_path = Path::new(home);
    if home.trim().is_empty() || !home_path.is_absolute() {
        return Err(refused(
            "outside_workspace",
            "Termux home is not available for trash.",
        ));
    }
    let base = home_path.join(".oopbot-trash");
    if kind == "oopbot" || kind == "home" || kind == "shared" {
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

pub(super) fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// Moves [from] to [to] without overwriting; across filesystems (EXDEV)
/// copies recursively — links recreated, never followed — then removes
/// the source. A failed copy removes its partial target.
pub(super) fn move_noreplace(from: &Path, to: &Path) -> Result<(), FilesErr> {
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
pub(super) fn copy_recursive(from: &Path, to: &Path) -> Result<(), FilesErr> {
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
pub(super) fn remove_recursive(path: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

pub(super) fn result_ok(path: &str) -> Value {
    json!({ "path": path, "ok": true })
}

pub(super) fn result_err(path: &str, ferr: &FilesErr) -> Value {
    json!({
        "path": path,
        "ok": false,
        "error": ferr.msg,
        "errorI18n": ferr.i18n,
        "errorCode": ferr.code,
    })
}

pub(super) fn paths_of(req: &Value) -> Vec<String> {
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
