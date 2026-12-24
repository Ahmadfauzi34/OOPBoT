//! Machine entries live under `<config_dir>/system/`; the config root
//! keeps only user furniture (`workspace/`, `memori/`, `data/`, root
//! `.md` files).
//!
//! Stage 1 of the migration (one transition release): every machine
//! entry is written through [`machine_write_path`] (`system/`, or the
//! legacy root while `system` exists but is not a real directory),
//! read through [`machine_read_path`] (`system/` first, the legacy root
//! copy only when no `system/` copy exists), and moved root → `system/`
//! by [`migrate_machine_entries`] at host/CLI/RPC start, before
//! auth/settings are read. The folder boundary is the guard (see
//! `machine_home`): a machine entry born inside `system/` is closed to
//! the agent and hidden from the Explorer without joining any name
//! list. `extensions/` and `bin/` are closed in full, with no
//! exception: both are code the machine runs, so an agent write there
//! would rewrite the machine's own behaviour at the next start.
//! `data/results/` deliberately does not move — receipts are the
//! owner's record to inspect in the Explorer — but it is closed to the
//! agent's direct file/shell access so `recall_get`'s per-chat scope
//! cannot be bypassed (guard in `machine_home`).
//!
//! Migration invariants:
//! - Bootstrap order is `mkdir system/` (idempotent; a mkdir race is
//!   harmless), then an exclusive lock on `system/.migration.lock`.
//!   The lock file stays permanently: deleting it would reopen the
//!   classic race where a third process creates a fresh lock while a
//!   second still holds the unlinked one. It lives inside `system/`,
//!   so the root never gains a machine entry just to move machine
//!   entries, and the guard covers it like everything else there.
//! - Per entry, `rename` root → `system/` (one filesystem, atomic).
//!   Never copy-then-delete. `auth.json` moves last, and only after a
//!   write probe inside `system/` succeeds; if the probe fails nothing
//!   moves and every read falls back to the root, so there is no state
//!   where login is lost. A root entry written later by an old-version
//!   process moves at the next start — idempotent, not once-and-blind.
//! - Conflict (both copies exist): `system/` is authoritative — new
//!   writes only ever land there, so the root copy is never legitimately
//!   newer. The root copy is not overwritten, not read, and not left in
//!   the root (that would retry-and-fail at every start); it is
//!   quarantined byte-identical under `system/conflicts/`, inside the
//!   same lock. Nothing is auto-deleted: a quarantined `auth.json` is a
//!   credential, and the machine does not delete credentials on its own
//!   initiative. Manual recovery (move it back by hand in Termux) stays
//!   possible. Directories conflict per file: root-only files union
//!   into `system/`, same-name files keep the `system/` copy and
//!   quarantine the root copy under its relative path.
//! - Transient ACP schedule sockets at the root are not moved: renaming
//!   a live socket file would strand the MCP client holding its old
//!   path. New sockets are born in `system/`; a root socket belongs to
//!   an old-version process, stays guarded by the legacy list, and
//!   vanishes when that process exits.
//! - Symlinks are never followed or moved: a `system/` that is a
//!   symlink (or not a real directory) rejects the migration whole —
//!   nothing moves, reads fall back to the root — and a root entry
//!   that is a symlink stays in the root under the legacy guard with
//!   an honest per-entry error, never renamed into `system/` where
//!   later writes would follow it out of the home.
//! - No completion marker: the folder state is the marker.

use super::machine_home::MACHINE_ENTRIES;
use super::time::epoch_ms;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The one machine folder under the config root.
pub(crate) const SYSTEM_DIR_NAME: &str = "system";

/// Migration order: everything else first, `auth.json` last, so a
/// failure mid-migration never strands login between two homes.
const MIGRATION_ORDER: &[&str] = &[
    "settings.json",
    "models.json",
    ".env",
    "crashes.json",
    "oopbot-debug.log",
    "sessions",
    "engines",
    "extensions",
    "bin",
    "tmp",
    "auth.json",
];

/// Directory entries whose root/system conflict is judged per file
/// (union), not as one whole-folder quarantine.
const DIRECTORY_ENTRIES: &[&str] = &["sessions", "engines", "extensions", "bin", "tmp"];

/// Deepest directory union recursion; deeper trees stay in the root
/// (reported as an error) instead of recursing without bound.
const MAX_UNION_DEPTH: usize = 64;

static PROBE_SEQ: AtomicU64 = AtomicU64::new(0);
static QUARANTINE_SEQ: AtomicU64 = AtomicU64::new(0);

/// `<config_dir>/system` — the machine folder for a config dir, default
/// (`~/.oopbot`) or custom (`OOPBOT_CONFIG_DIR`) alike.
pub(crate) fn system_dir(config_dir: &Path) -> PathBuf {
    config_dir.join(SYSTEM_DIR_NAME)
}

/// The one assessment every machine path shares: `system/` may be
/// used only when it is a real directory or absent (migration
/// creates it at start). A `system` that exists as a symlink/file
/// is never followed — every path below falls back to the legacy
/// root instead, so no write, translation, socket, or backup step
/// can land outside the home through it.
pub(crate) fn system_is_real_or_absent(config_dir: &Path) -> bool {
    match system_dir(config_dir).symlink_metadata() {
        Ok(meta) => meta.file_type().is_dir(),
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    }
}

/// The directory machine entries effectively live in: `system/` when
/// [`system_is_real_or_absent`], else the legacy config root.
pub(crate) fn effective_machine_dir(config_dir: &Path) -> PathBuf {
    if system_is_real_or_absent(config_dir) {
        system_dir(config_dir)
    } else {
        config_dir.to_path_buf()
    }
}

/// Where a machine entry is written: inside `system/`, unless
/// `system` exists but is not a real directory (symlink/file) — then
/// the legacy root, so a write never follows a symlink out of the
/// home after the migration rejected that same `system`. An absent
/// `system` still resolves inside it: migration creates it at start,
/// before any write.
pub(crate) fn machine_write_path(config_dir: &Path, entry: &str) -> PathBuf {
    effective_machine_dir(config_dir).join(entry)
}

/// Where a machine entry is read from during the transition: the
/// `system/` copy when it exists, else the legacy root copy. Once a
/// `system/` copy exists the root copy is never read again — it is
/// stale by construction and the next migration quarantines it.
pub(crate) fn machine_read_path(config_dir: &Path, entry: &str) -> PathBuf {
    let system_path = machine_write_path(config_dir, entry);
    if system_path.symlink_metadata().is_ok() {
        system_path
    } else {
        config_dir.join(entry)
    }
}

/// `<config_dir>/system/sessions` — where new session files are born.
pub(crate) fn sessions_dir(config_dir: &Path) -> PathBuf {
    machine_write_path(config_dir, "sessions")
}

/// Translate a stored absolute path under the legacy root entry
/// (`<config_dir>/sessions/…`, `<config_dir>/engines/…`, …) to its
/// `system/` home. Paths outside the legacy entries pass through
/// unchanged. This is the read-side mapping for paths persisted before
/// the migration (app DB, schedule ownership, engine manifest
/// `command`, session `parentSession`): the store is not rewritten
/// wholesale, the prefix is translated where it is read.
///
/// The already-canonical spelling (`<config_dir>/system/sessions/…`)
/// is judged by the same assessment: while `system` is a real
/// directory (or absent) it stands, but a `system` symlink/file
/// de-translates it back to the legacy root entry — canonical
/// spellings are minted unconditionally by the app's session index
/// and sent back to the engine, so leaving them unjudged would let
/// a write/delete follow the symlink out of the home.
pub(crate) fn translate_legacy_machine_path(config_dir: &Path, path: &Path) -> PathBuf {
    let Ok(rel) = path.strip_prefix(config_dir) else {
        return path.to_path_buf();
    };
    let mut components = rel.components();
    let Some(Component::Normal(first)) = components.next() else {
        return path.to_path_buf();
    };
    if first == SYSTEM_DIR_NAME {
        // Canonical spelling: only a machine entry under `system/`
        // de-translates, and only while `system` is not a real
        // directory.
        let Some(Component::Normal(entry)) = components.next() else {
            return path.to_path_buf();
        };
        if !MACHINE_ENTRIES.contains(&entry.to_string_lossy().as_ref())
            || system_is_real_or_absent(config_dir)
        {
            return path.to_path_buf();
        }
        return config_dir.join(rel.strip_prefix(SYSTEM_DIR_NAME).unwrap_or(rel));
    }
    let first = first.to_string_lossy();
    if !MACHINE_ENTRIES.contains(&first.as_ref()) {
        return path.to_path_buf();
    }
    if !system_is_real_or_absent(config_dir) {
        // `system` is a symlink/file: translating would point the
        // caller outside the home. Stay on the legacy root path.
        return path.to_path_buf();
    }
    system_dir(config_dir).join(rel)
}

/// Resolve a stored session path for opening: the translated `system/`
/// path when it exists, the legacy root path when only it exists
/// (migration has not run or could not move it — fallback), and the
/// translated path when neither exists, so a recreated file is born in
/// `system/`, never back in the root.
pub(crate) fn resolve_session_path(config_dir: &Path, path: &Path) -> PathBuf {
    let translated = translate_legacy_machine_path(config_dir, path);
    if translated != path && !system_is_real_or_absent(config_dir) {
        // De-translated canonical spelling: the root path stands
        // unconditionally — falling back to the stored path because
        // only the copy through the `system` symlink exists would
        // reopen the outside-the-home write this assessment closes.
        return translated;
    }
    if translated == path || translated.exists() || !path.exists() {
        translated
    } else {
        path.to_path_buf()
    }
}

/// The same translation without a known config dir, for stored paths
/// that name the home themselves (`…/.oopbot/sessions/…` →
/// `…/.oopbot/system/sessions/…`). Only the exact `.oopbot` segment
/// followed by `sessions` is rewritten; anything else passes through.
/// The canonical spelling (`…/.oopbot/system/sessions/…`) is judged
/// by the same assessment as [`translate_legacy_machine_path`]: a
/// `system` symlink/file under that home de-translates it back to
/// `…/.oopbot/sessions/…`.
pub(crate) fn translate_oopbot_session_path(path: &Path) -> PathBuf {
    let components: Vec<Component> = path.components().collect();
    for (idx, pair) in components.windows(2).enumerate() {
        let (Component::Normal(home), Component::Normal(entry)) = (pair[0], pair[1]) else {
            continue;
        };
        if home != ".oopbot" {
            continue;
        }
        // Same assessment as the config-dir paths: a `system`
        // symlink/file under this home is never translated through;
        // the legacy root path stands.
        let config_dir: PathBuf = components[..=idx]
            .iter()
            .map(|component| component.as_os_str())
            .collect();
        if entry == "sessions" {
            if !system_is_real_or_absent(&config_dir) {
                return path.to_path_buf();
            }
            let mut out = PathBuf::new();
            for (pos, component) in components.iter().enumerate() {
                out.push(component.as_os_str());
                if pos == idx {
                    out.push(SYSTEM_DIR_NAME);
                }
            }
            return out;
        }
        if entry == SYSTEM_DIR_NAME
            && matches!(components.get(idx + 2), Some(Component::Normal(next)) if *next == "sessions")
            && !system_is_real_or_absent(&config_dir)
        {
            // Canonical spelling through a bad `system`: drop the
            // `system` segment, landing on the legacy root entry.
            let mut out = PathBuf::new();
            for (pos, component) in components.iter().enumerate() {
                if pos != idx + 1 {
                    out.push(component.as_os_str());
                }
            }
            return out;
        }
    }
    path.to_path_buf()
}

/// [`resolve_session_path`] for a stored `…/.oopbot/sessions/…` path
/// whose config dir the caller does not hold.
pub(crate) fn resolve_oopbot_session_path(path: &Path) -> PathBuf {
    let translated = translate_oopbot_session_path(path);
    if translated.components().count() < path.components().count() {
        // De-translated canonical spelling (the `system` segment was
        // dropped because it is not a real directory): the root path
        // stands unconditionally, never the copy through the symlink.
        return translated;
    }
    if translated == path || translated.exists() || !path.exists() {
        translated
    } else {
        path.to_path_buf()
    }
}

/// What one migration run did. Per-entry failures are collected, not
/// fatal: the entries that could move did, the rest stay readable
/// through the root fallback and retry at the next start.
#[derive(Debug, Default)]
pub(crate) struct MigrationOutcome {
    pub(crate) moved: usize,
    pub(crate) quarantined: usize,
    pub(crate) errors: Vec<String>,
}

/// Move every legacy machine entry from the config root into
/// `system/`, under the permanent lock, auth last after the write
/// probe. An `Err` means bootstrap itself failed (config/`system/`
/// could not be created, the lock could not be taken, or the probe
/// failed) and nothing moved — reads fall back to the root exactly as
/// before the migration existed.
pub(crate) fn migrate_machine_entries(config_dir: &Path) -> io::Result<MigrationOutcome> {
    migrate_with_probe(config_dir, &probe_system_writable)
}

/// [`migrate_machine_entries`] for start paths: failure is logged and
/// swallowed, because a host/CLI/RPC that refuses to start over an
/// unmigrated root would lock the owner out of the fallback that keeps
/// login working.
pub(crate) fn migrate_machine_entries_best_effort(config_dir: &Path) {
    match migrate_machine_entries(config_dir) {
        Ok(outcome) => {
            for error in &outcome.errors {
                eprintln!("[oopbot] migrasi system/ sebagian gagal: {error}");
            }
        }
        Err(error) => {
            eprintln!(
                "[oopbot] migrasi system/ gagal ({error}); entri mesin tetap dibaca dari root"
            );
        }
    }
}

fn migrate_with_probe(
    config_dir: &Path,
    probe: &dyn Fn(&Path) -> io::Result<()>,
) -> io::Result<MigrationOutcome> {
    std::fs::create_dir_all(config_dir)?;
    let system = system_dir(config_dir);
    // Idempotent mkdir first: the lock lives inside system/, so the
    // folder must exist before anyone can lock. A mkdir race between
    // two starters is harmless — both then contend on the same lock.
    match std::fs::create_dir(&system) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    // Never migrate through a symlink: `is_dir()` would follow one
    // out of the home and land credentials where the folder guard
    // does not judge them machine-owned. A `system/` that is not a
    // real directory rejects the migration whole; nothing moves and
    // reads fall back to the root.
    if !system_is_real_or_absent(config_dir) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "system/ bukan direktori nyata (symlink/file); migrasi ditolak, entri tetap di root",
        ));
    }
    let _lock = MigrationLock::acquire(&system.join(".migration.lock"))?;
    // Auth safety gate: prove system/ is writable before anything
    // moves. A failed probe moves nothing at all.
    probe(&system)?;

    let mut outcome = MigrationOutcome::default();
    for entry in MIGRATION_ORDER {
        let root_path = config_dir.join(entry);
        let Ok(root_meta) = root_path.symlink_metadata() else {
            continue;
        };
        if root_meta.file_type().is_symlink() {
            // Never rename a symlink into system/: later writes
            // would follow it out of the home. It stays in the root
            // under the legacy guard; the error is honest and the
            // entry retries (and re-reports) at the next start.
            outcome
                .errors
                .push(format!("{entry}: symlink di root tidak dimigrasi"));
            continue;
        }
        let system_path = system.join(entry);
        let result = if DIRECTORY_ENTRIES.contains(entry) {
            union_entry(&root_path, &system_path, Path::new(entry), 0, &mut outcome)
        } else {
            move_or_quarantine(&root_path, &system_path, Path::new(entry), &mut outcome)
        };
        if let Err(error) = result {
            outcome.errors.push(format!("{entry}: {error}"));
        }
    }
    Ok(outcome)
}

/// Write+remove a probe file inside `system/`. Create-new with a
/// pid+sequence name so a leftover from a crashed run never collides.
fn probe_system_writable(system: &Path) -> io::Result<()> {
    let seq = PROBE_SEQ.fetch_add(1, Ordering::Relaxed);
    let probe = system.join(format!(".migration-probe-{}-{seq}", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)?;
    let written = file.write_all(b"ok").and_then(|()| file.sync_all());
    drop(file);
    let removed = std::fs::remove_file(&probe);
    written.and(removed)
}

/// Move `root_path` to `system_path` when the target is free;
/// quarantine the root copy when `system/` already holds one
/// (`system/` is authoritative). `rel` is the entry-relative path the
/// quarantine preserves.
fn move_or_quarantine(
    root_path: &Path,
    system_path: &Path,
    rel: &Path,
    outcome: &mut MigrationOutcome,
) -> io::Result<()> {
    if system_path.symlink_metadata().is_err() {
        std::fs::rename(root_path, system_path)?;
        outcome.moved += 1;
        return Ok(());
    }
    quarantine(root_path, system_path, rel, outcome)
}

/// Directory union: root-only children move in, same-name children
/// recurse (directories) or quarantine (files), and the emptied root
/// directory is removed. A root entry that is not a real directory
/// (file, symlink) against a `system/` directory — or the reverse —
/// is a plain conflict, quarantined whole; symlinks are never
/// followed into the union.
fn union_entry(
    root_path: &Path,
    system_path: &Path,
    rel: &Path,
    depth: usize,
    outcome: &mut MigrationOutcome,
) -> io::Result<()> {
    if system_path.symlink_metadata().is_err() {
        std::fs::rename(root_path, system_path)?;
        outcome.moved += 1;
        return Ok(());
    }
    let root_is_dir = root_path
        .symlink_metadata()
        .map(|meta| meta.is_dir())
        .unwrap_or(false);
    let system_is_dir = system_path
        .symlink_metadata()
        .map(|meta| meta.is_dir())
        .unwrap_or(false);
    if !root_is_dir || !system_is_dir {
        return quarantine(root_path, system_path, rel, outcome);
    }
    if depth >= MAX_UNION_DEPTH {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: direktori terlalu dalam untuk union", rel.display()),
        ));
    }
    let mut children: Vec<PathBuf> = std::fs::read_dir(root_path)?
        .flatten()
        .map(|entry| entry.path())
        .collect();
    children.sort();
    for child in children {
        let Some(name) = child.file_name().map(|name| name.to_os_string()) else {
            continue;
        };
        let child_rel = rel.join(&name);
        let child_system = system_path.join(&name);
        let child_is_dir = child
            .symlink_metadata()
            .map(|meta| meta.is_dir())
            .unwrap_or(false);
        let result = if child_is_dir {
            union_entry(&child, &child_system, &child_rel, depth + 1, outcome)
        } else {
            move_or_quarantine(&child, &child_system, &child_rel, outcome)
        };
        if let Err(error) = result {
            outcome
                .errors
                .push(format!("{}: {error}", child_rel.display()));
        }
    }
    // Only removes when empty: a child that failed to move keeps the
    // root directory (and the fallback) alive for the next start.
    match std::fs::remove_dir(root_path) {
        Ok(()) => Ok(()),
        Err(error)
            if root_path
                .read_dir()
                .is_ok_and(|mut dir| dir.next().is_some()) =>
        {
            let _ = error;
            Ok(())
        }
        Err(error) => Err(error),
    }
}

/// Rename the losing root copy into `system/conflicts/<rel>.<timestamp>`
/// byte-identical. The timestamp (plus pid/sequence on collision)
/// keeps repeated conflicts from overwriting an earlier quarantine.
fn quarantine(
    root_path: &Path,
    system_path: &Path,
    rel: &Path,
    outcome: &mut MigrationOutcome,
) -> io::Result<()> {
    // system_path is <config>/system/<entry>/…; conflicts live beside
    // the entries, at <config>/system/conflicts/<rel>.<timestamp>.
    let entry_depth = rel.components().count();
    let mut system_root = system_path.to_path_buf();
    for _ in 0..entry_depth {
        system_root.pop();
    }
    let conflicts = system_root.join("conflicts");
    let mut target = conflicts.join(rel);
    let leaf = format!(
        "{}.{}",
        target
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "entry".to_string()),
        epoch_ms()
    );
    target.set_file_name(leaf);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    while target.symlink_metadata().is_ok() {
        let seq = QUARANTINE_SEQ.fetch_add(1, Ordering::Relaxed);
        let name = format!(
            "{}-{}-{seq}",
            target
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "entry".to_string()),
            std::process::id()
        );
        target.set_file_name(name);
    }
    std::fs::rename(root_path, &target)?;
    outcome.quarantined += 1;
    Ok(())
}

/// Exclusive advisory lock on the permanent `system/.migration.lock`.
/// Blocking: the loser of a start race waits, then sees the finished
/// state and no-ops. Released by closing the file on drop; the file
/// itself is never deleted (see module docs).
struct MigrationLock {
    _file: File,
}

impl MigrationLock {
    fn acquire(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        lock_exclusive(&file)?;
        Ok(Self { _file: file })
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn lock_exclusive(file: &File) -> io::Result<()> {
    use std::os::unix::io::AsRawFd;
    loop {
        // SAFETY: flock on a live fd owned by `file`; the lock is
        // released when the fd closes.
        let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
        if result == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn lock_exclusive(_file: &File) -> io::Result<()> {
    // No flock on this target: migration is still idempotent and
    // rename-atomic per entry, only the start race is unserialized.
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_config(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "oopbot-system-dir-{tag}-{}-{}",
            std::process::id(),
            epoch_ms()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, contents: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    /// Falsifier 1: a full legacy root migrates byte-identical and the
    /// root is left with only user furniture.
    #[test]
    fn full_root_migrates_byte_identical_and_root_is_clean() {
        let config = temp_config("full");
        write(&config.join("auth.json"), "{\"google\":{\"apiKey\":\"k\"}}");
        write(
            &config.join("settings.json"),
            "{\"defaultProvider\":\"google\"}",
        );
        write(&config.join("models.json"), "{\"providers\":{}}");
        write(&config.join(".env"), "KEY=value\n");
        write(&config.join("crashes.json"), "[]");
        write(&config.join("oopbot-debug.log"), "log-line\n");
        write(
            &config.join("sessions/proj/s1.jsonl"),
            "{\"type\":\"session\"}\n",
        );
        write(&config.join("engines/antigravity/manifest.json"), "{}");
        write(&config.join("extensions/ext/index.js"), "export {};\n");
        write(&config.join("bin/helper"), "#!/bin/sh\n");
        write(&config.join("tmp/scratch"), "scratch");
        write(&config.join("workspace/notes.md"), "mine");
        write(&config.join("MEMORY.md"), "# memory");
        write(&config.join("data/results/r.json"), "{}");

        let outcome = migrate_machine_entries(&config).unwrap();
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        assert_eq!(outcome.quarantined, 0);

        let system = system_dir(&config);
        assert_eq!(
            std::fs::read_to_string(system.join("auth.json")).unwrap(),
            "{\"google\":{\"apiKey\":\"k\"}}"
        );
        assert_eq!(
            std::fs::read_to_string(system.join("sessions/proj/s1.jsonl")).unwrap(),
            "{\"type\":\"session\"}\n"
        );
        assert_eq!(
            std::fs::read_to_string(system.join("extensions/ext/index.js")).unwrap(),
            "export {};\n"
        );
        for entry in MACHINE_ENTRIES {
            assert!(
                config.join(entry).symlink_metadata().is_err(),
                "root still holds {entry}"
            );
            assert!(system.join(entry).exists(), "system/ missing {entry}");
        }
        // Furniture untouched; the lock lives inside system/, never root.
        assert_eq!(
            std::fs::read_to_string(config.join("workspace/notes.md")).unwrap(),
            "mine"
        );
        assert!(config.join("data/results/r.json").exists());
        assert!(system.join(".migration.lock").is_file());
        assert!(config.join(".migration.lock").symlink_metadata().is_err());
        let _ = std::fs::remove_dir_all(&config);
    }

    /// Falsifier 2: a second run is a no-op, and a root entry written
    /// afterwards (old-version process) moves at the next start.
    #[test]
    fn second_run_is_noop_and_late_root_entry_moves() {
        let config = temp_config("twice");
        write(&config.join("auth.json"), "first");
        migrate_machine_entries(&config).unwrap();
        let second = migrate_machine_entries(&config).unwrap();
        assert_eq!(second.moved, 0);
        assert_eq!(second.quarantined, 0);
        assert!(second.errors.is_empty());

        write(&config.join("settings.json"), "late");
        let third = migrate_machine_entries(&config).unwrap();
        assert_eq!(third.moved, 1);
        assert_eq!(
            std::fs::read_to_string(system_dir(&config).join("settings.json")).unwrap(),
            "late"
        );
        assert!(config.join("settings.json").symlink_metadata().is_err());
        let _ = std::fs::remove_dir_all(&config);
    }

    /// Falsifier 3: when `system/` cannot be written (probe fails),
    /// nothing moves and auth stays readable from the root fallback.
    #[test]
    fn failed_probe_moves_nothing_and_auth_falls_back_to_root() {
        let config = temp_config("probe");
        write(&config.join("auth.json"), "{\"google\":{}}");
        write(&config.join("settings.json"), "{}");
        let failing = |_: &Path| {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "read-only system",
            ))
        };
        assert!(migrate_with_probe(&config, &failing).is_err());
        assert!(config.join("auth.json").is_file());
        assert!(config.join("settings.json").is_file());
        assert_eq!(
            machine_read_path(&config, "auth.json"),
            config.join("auth.json")
        );
        let _ = std::fs::remove_dir_all(&config);
    }

    /// Falsifier 4 + 10: two starters racing from a full root produce
    /// one result — every entry moved exactly once, none lost or
    /// quarantined — with the lock inside `system/`.
    #[test]
    fn concurrent_migrations_produce_one_result() {
        let config = temp_config("race");
        write(&config.join("auth.json"), "auth-bytes");
        write(&config.join("settings.json"), "settings-bytes");
        write(&config.join("sessions/proj/s1.jsonl"), "session-bytes");
        write(&config.join("engines/e/manifest.json"), "manifest-bytes");

        let handles: Vec<_> = (0..4)
            .map(|_| {
                let config = config.clone();
                std::thread::spawn(move || migrate_machine_entries(&config))
            })
            .collect();
        let mut moved = 0;
        for handle in handles {
            let outcome = handle.join().unwrap().unwrap();
            assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
            assert_eq!(outcome.quarantined, 0);
            moved += outcome.moved;
        }
        assert_eq!(moved, 4, "each entry moved exactly once across racers");
        let system = system_dir(&config);
        assert_eq!(
            std::fs::read_to_string(system.join("auth.json")).unwrap(),
            "auth-bytes"
        );
        assert_eq!(
            std::fs::read_to_string(system.join("sessions/proj/s1.jsonl")).unwrap(),
            "session-bytes"
        );
        assert!(system.join(".migration.lock").is_file());
        assert!(config.join(".migration.lock").symlink_metadata().is_err());
        let _ = std::fs::remove_dir_all(&config);
    }

    /// M1 regression: a `system/` symlink pointing outside rejects
    /// the migration whole — credentials never land outside the
    /// home, auth stays readable from the root fallback. A plain
    /// file at `system/` rejects the same way.
    #[cfg(unix)]
    #[test]
    fn system_symlink_or_file_rejects_migration_and_root_fallback_holds() {
        let config = temp_config("system-symlink");
        let outside = temp_config("system-outside");
        write(&config.join("auth.json"), "root-auth");
        std::os::unix::fs::symlink(&outside, system_dir(&config)).unwrap();
        assert!(migrate_machine_entries(&config).is_err());
        assert_eq!(
            std::fs::read_to_string(config.join("auth.json")).unwrap(),
            "root-auth"
        );
        assert!(outside.join("auth.json").symlink_metadata().is_err());
        assert_eq!(
            machine_read_path(&config, "auth.json"),
            config.join("auth.json")
        );
        // M1-sisa probe: the first write after the rejection (a token
        // refresh) must land in the root too, never follow the
        // symlink outside, and reads must keep choosing the root.
        write(&machine_write_path(&config, "auth.json"), "refreshed-auth");
        assert!(outside.join("auth.json").symlink_metadata().is_err());
        assert_eq!(
            std::fs::read_to_string(config.join("auth.json")).unwrap(),
            "refreshed-auth"
        );
        assert_eq!(
            machine_read_path(&config, "auth.json"),
            config.join("auth.json")
        );
        // M1-sisa-2 probe: session translation/resolution must not
        // point through the symlink either — a stored legacy path
        // stays on the root, whether or not a file was planted
        // outside, so a recreated transcript is born in the root.
        let legacy = config.join("sessions/proj/s1.jsonl");
        assert_eq!(translate_legacy_machine_path(&config, &legacy), legacy);
        assert_eq!(resolve_session_path(&config, &legacy), legacy);
        write(&outside.join("sessions/proj/s1.jsonl"), "planted");
        assert_eq!(resolve_session_path(&config, &legacy), legacy);
        // M1-sisa-3 probe: the already-canonical spelling the app
        // index mints (`system/sessions/…`) must de-translate to the
        // root under the same assessment — with the real transcript
        // in the root, and even when only the planted outside copy
        // exists (resolve must not fall back through the symlink).
        write(&legacy, "root-session");
        let canonical = config.join("system/sessions/proj/s1.jsonl");
        assert_eq!(translate_legacy_machine_path(&config, &canonical), legacy);
        assert_eq!(resolve_session_path(&config, &canonical), legacy);
        assert_eq!(
            translate_legacy_machine_path(&config, &config.join("system/auth.json")),
            config.join("auth.json")
        );
        assert_eq!(
            translate_legacy_machine_path(&config, &config.join("system/workspace/x.md")),
            config.join("system/workspace/x.md"),
            "non-machine entries under system/ are not de-translated"
        );
        write(&outside.join("sessions/proj/s2.jsonl"), "planted-only");
        assert_eq!(
            resolve_session_path(&config, &config.join("system/sessions/proj/s2.jsonl")),
            config.join("sessions/proj/s2.jsonl")
        );
        assert_eq!(sessions_dir(&config), config.join("sessions"));
        assert_eq!(effective_machine_dir(&config), config);
        // Same for the config-dir-less spelling: a home whose
        // `system` is a symlink keeps its legacy session path.
        let home = config.join(".oopbot");
        std::fs::create_dir_all(&home).unwrap();
        std::os::unix::fs::symlink(&outside, home.join("system")).unwrap();
        let home_legacy = home.join("sessions/proj/s1.jsonl");
        assert_eq!(translate_oopbot_session_path(&home_legacy), home_legacy);
        assert_eq!(resolve_oopbot_session_path(&home_legacy), home_legacy);
        // Canonical home spelling de-translates the same way; the
        // root copy does not exist here, only the planted outside
        // one, and resolve still lands on the root.
        let home_canonical = home.join("system/sessions/proj/s1.jsonl");
        assert_eq!(translate_oopbot_session_path(&home_canonical), home_legacy);
        assert_eq!(resolve_oopbot_session_path(&home_canonical), home_legacy);
        let _ = std::fs::remove_dir_all(&config);
        let _ = std::fs::remove_dir_all(&outside);

        let config = temp_config("system-file");
        write(&config.join("auth.json"), "root-auth");
        write(&system_dir(&config), "not a directory");
        assert!(migrate_machine_entries(&config).is_err());
        assert_eq!(
            machine_write_path(&config, "auth.json"),
            config.join("auth.json")
        );
        assert_eq!(
            translate_legacy_machine_path(&config, &config.join("system/auth.json")),
            config.join("auth.json"),
            "canonical spelling de-translates when system is a plain file too"
        );
        assert_eq!(
            std::fs::read_to_string(config.join("auth.json")).unwrap(),
            "root-auth"
        );
        let _ = std::fs::remove_dir_all(&config);
    }

    /// M1 regression: root entries that are symlinks (a directory
    /// entry and `auth.json`) are never renamed into `system/` —
    /// they stay in the root with an honest error, while real
    /// entries beside them still migrate.
    #[cfg(unix)]
    #[test]
    fn root_symlink_entries_are_not_renamed_into_system() {
        let config = temp_config("root-symlink");
        let outside = temp_config("root-symlink-outside");
        write(&outside.join("s1.jsonl"), "outside-session");
        write(&outside.join("auth-target.json"), "outside-auth");
        std::os::unix::fs::symlink(&outside, config.join("sessions")).unwrap();
        std::os::unix::fs::symlink(outside.join("auth-target.json"), config.join("auth.json"))
            .unwrap();
        write(&config.join("settings.json"), "settings-bytes");

        let outcome = migrate_machine_entries(&config).unwrap();
        assert_eq!(outcome.moved, 1, "only the real entry moves");
        assert_eq!(outcome.quarantined, 0);
        assert_eq!(outcome.errors.len(), 2, "{:?}", outcome.errors);
        assert!(config
            .join("sessions")
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(config
            .join("auth.json")
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_symlink());
        let system = system_dir(&config);
        assert!(system.join("sessions").symlink_metadata().is_err());
        assert!(system.join("auth.json").symlink_metadata().is_err());
        assert_eq!(
            std::fs::read_to_string(system.join("settings.json")).unwrap(),
            "settings-bytes"
        );
        assert_eq!(
            std::fs::read_to_string(outside.join("s1.jsonl")).unwrap(),
            "outside-session"
        );
        let _ = std::fs::remove_dir_all(&config);
        let _ = std::fs::remove_dir_all(&outside);
    }

    /// Falsifier 8: both copies of `auth.json` — `system/` is read,
    /// the root copy is quarantined byte-identical, the root is clean,
    /// and the next start does not pile up another quarantine.
    #[test]
    fn conflicting_auth_quarantines_root_copy_and_stays_noop() {
        let config = temp_config("conflict-file");
        write(&system_dir(&config).join("auth.json"), "system-auth");
        write(&config.join("auth.json"), "root-auth");

        let outcome = migrate_machine_entries(&config).unwrap();
        assert_eq!(outcome.quarantined, 1);
        assert!(config.join("auth.json").symlink_metadata().is_err());
        assert_eq!(
            std::fs::read_to_string(machine_read_path(&config, "auth.json")).unwrap(),
            "system-auth"
        );
        let conflicts: Vec<PathBuf> = std::fs::read_dir(system_dir(&config).join("conflicts"))
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        assert_eq!(conflicts.len(), 1);
        assert!(
            conflicts[0]
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("auth.json.")
        );
        assert_eq!(std::fs::read_to_string(&conflicts[0]).unwrap(), "root-auth");

        let again = migrate_machine_entries(&config).unwrap();
        assert_eq!(again.moved, 0);
        assert_eq!(again.quarantined, 0);
        assert_eq!(
            std::fs::read_dir(system_dir(&config).join("conflicts"))
                .unwrap()
                .count(),
            1
        );
        let _ = std::fs::remove_dir_all(&config);
    }

    /// Falsifier 9: directory conflict unions per file — the root-only
    /// session joins, the same-name session keeps the `system/` copy,
    /// and the root copy is quarantined under its relative path.
    #[test]
    fn conflicting_sessions_union_per_file_with_relative_quarantine() {
        let config = temp_config("conflict-dir");
        write(
            &system_dir(&config).join("sessions/proj/shared.jsonl"),
            "system-shared",
        );
        write(&config.join("sessions/proj/shared.jsonl"), "root-shared");
        write(&config.join("sessions/proj/unique.jsonl"), "root-unique");
        write(
            &config.join("sessions/proj/subagents/s1/t.jsonl"),
            "root-sub",
        );

        let outcome = migrate_machine_entries(&config).unwrap();
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        assert_eq!(outcome.quarantined, 1);
        let system = system_dir(&config);
        assert_eq!(
            std::fs::read_to_string(system.join("sessions/proj/shared.jsonl")).unwrap(),
            "system-shared"
        );
        assert_eq!(
            std::fs::read_to_string(system.join("sessions/proj/unique.jsonl")).unwrap(),
            "root-unique"
        );
        assert_eq!(
            std::fs::read_to_string(system.join("sessions/proj/subagents/s1/t.jsonl")).unwrap(),
            "root-sub"
        );
        assert!(config.join("sessions").symlink_metadata().is_err());
        let quarantined: Vec<PathBuf> = std::fs::read_dir(system.join("conflicts/sessions/proj"))
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        assert_eq!(quarantined.len(), 1);
        assert!(
            quarantined[0]
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("shared.jsonl.")
        );
        assert_eq!(
            std::fs::read_to_string(&quarantined[0]).unwrap(),
            "root-shared"
        );
        let _ = std::fs::remove_dir_all(&config);
    }

    /// Falsifier 5 (engine half): a stored legacy session path maps to
    /// `system/sessions/…`; when only the root copy exists it is still
    /// the one opened (fallback), and a missing file recreates in
    /// `system/`.
    #[test]
    fn legacy_session_path_translates_with_root_fallback() {
        let config = temp_config("translate");
        let legacy = config.join("sessions/proj/s1.jsonl");
        assert_eq!(
            translate_legacy_machine_path(&config, &legacy),
            config.join("system/sessions/proj/s1.jsonl")
        );
        assert_eq!(
            translate_legacy_machine_path(&config, &config.join("workspace/x.md")),
            config.join("workspace/x.md")
        );
        // Neither exists: recreation lands in system/.
        assert_eq!(
            resolve_session_path(&config, &legacy),
            config.join("system/sessions/proj/s1.jsonl")
        );
        // Only root exists: fallback opens the root copy.
        write(&legacy, "root-session");
        assert_eq!(resolve_session_path(&config, &legacy), legacy);
        // Migrated: the system copy wins.
        migrate_machine_entries(&config).unwrap();
        assert_eq!(
            resolve_session_path(&config, &legacy),
            config.join("system/sessions/proj/s1.jsonl")
        );
        // Canonical spelling stands while system/ is a real directory.
        let canonical = config.join("system/sessions/proj/s1.jsonl");
        assert_eq!(
            translate_legacy_machine_path(&config, &canonical),
            canonical
        );
        assert_eq!(resolve_session_path(&config, &canonical), canonical);
        // Generic home spelling, no config dir held.
        let home_legacy = Path::new("/data/home/.oopbot/sessions/proj/s1.jsonl");
        assert_eq!(
            translate_oopbot_session_path(home_legacy),
            Path::new("/data/home/.oopbot/system/sessions/proj/s1.jsonl")
        );
        assert_eq!(
            translate_oopbot_session_path(Path::new(
                "/data/home/.oopbot/system/sessions/proj/s1.jsonl"
            )),
            Path::new("/data/home/.oopbot/system/sessions/proj/s1.jsonl"),
            "absent system/ keeps the canonical spelling"
        );
        assert_eq!(
            translate_oopbot_session_path(Path::new("/data/home/.oopbot/workspace/sessions/x")),
            Path::new("/data/home/.oopbot/workspace/sessions/x")
        );
        let _ = std::fs::remove_dir_all(&config);
    }

    /// Falsifier 7 (engine half): a custom config dir migrates and
    /// guards the same way; furniture seeding stays the seed's own
    /// `.oopbot`-name decision, untouched here.
    #[test]
    fn custom_config_dir_migrates_the_same() {
        let config = temp_config("custom-config");
        write(&config.join("auth.json"), "custom-auth");
        write(&config.join("sessions/p/s.jsonl"), "custom-session");
        let outcome = migrate_machine_entries(&config).unwrap();
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        assert_eq!(
            std::fs::read_to_string(system_dir(&config).join("auth.json")).unwrap(),
            "custom-auth"
        );
        assert!(!config.join("workspace").exists(), "no furniture seeded");
        assert!(!config.join("README.md").exists(), "no furniture seeded");
        let _ = std::fs::remove_dir_all(&config);
    }

    /// Read fallback is one-way: `system/` present means the root copy
    /// is never read, even before the next migration quarantines it.
    #[test]
    fn read_path_prefers_system_and_never_reads_stale_root() {
        let config = temp_config("read-path");
        write(&config.join("settings.json"), "root");
        assert_eq!(
            machine_read_path(&config, "settings.json"),
            config.join("settings.json")
        );
        assert_eq!(
            machine_write_path(&config, "settings.json"),
            system_dir(&config).join("settings.json"),
            "absent system/ still resolves inside it"
        );
        write(&system_dir(&config).join("settings.json"), "system");
        assert_eq!(
            machine_read_path(&config, "settings.json"),
            system_dir(&config).join("settings.json")
        );
        assert_eq!(
            machine_write_path(&config, "settings.json"),
            system_dir(&config).join("settings.json")
        );
        let _ = std::fs::remove_dir_all(&config);
    }
}
