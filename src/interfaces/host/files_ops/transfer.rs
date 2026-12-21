//! Transfer family: move/copy within one root — not Android↔host transfer
//! (that is the chunk family); named for the in-root move it performs.

use super::common::{
    canonical_root, copy_recursive, effective_path, entry_name, lexical_entry, move_noreplace,
    paths_of, refused, result_err, touches_trash, trash_base,
};
use super::super::browse_files::{name_taken_err, rel_join, resolve_scoped_path};
use serde_json::{json, Value};
use std::path::Path;

/// `oopbot_files_move` / `oopbot_files_copy`: each path into folder
/// `dest` of the same root, refusing overwrite and a move/copy into the
/// entry's own descendant. Cross-root paste never reaches here: the
/// client holds one root's clipboard and the request names one root.
pub(in super::super) fn transfer(req: &Value, root: &str, _kind: &str, home: &str, copy: bool) -> Value {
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
