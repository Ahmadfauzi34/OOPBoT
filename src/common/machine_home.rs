//! Machine-owned entries at the root of OOPBoT's home (`~/.oopbot`).
//!
//! The home doubles as the engine config dir, so credentials
//! (`auth.json`), engine config (`settings.json`, `models.json`),
//! session transcripts (`sessions/`), and installed engines/extensions
//! sit beside the user-owned furniture (`workspace/`, `memori/`, the
//! root `.md` files, `data/`). The machine entries are not the agent's
//! to read or edit and not the Explorer's to show: every surface that
//! lists, reads, or writes files judges a path against this one list,
//! so hiding cannot drift between the Explorer and the agent tools.
//! The app itself keeps full access through its own host operations
//! (auth status, session listing), which never pass through here.

use std::path::{Component, Path, PathBuf};

/// Root entries of `~/.oopbot` owned by the machine, files and folders
/// alike; anything under a listed folder is machine-owned too.
pub(crate) const MACHINE_ENTRIES: &[&str] = &[
    "auth.json",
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
];

/// Whether a single root entry name is machine-owned. The transient ACP
/// schedule sockets (`acp-schedules-<pid>-<seq>.sock`) count too.
pub(crate) fn is_machine_entry_name(name: &str) -> bool {
    MACHINE_ENTRIES.contains(&name)
        || (name.starts_with("acp-schedules-") && name.ends_with(".sock"))
}

/// Lexically normalized absolute form of `path`: relative paths join the
/// current directory, `.` drops, `..` pops. No filesystem access, so a
/// not-yet-existing write target is judged by its spelling.
fn lexical_absolute(path: &Path) -> PathBuf {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    };
    let mut out = PathBuf::new();
    for comp in joined.components() {
        match comp {
            Component::RootDir => out.push("/"),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(part) => out.push(part),
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
        }
    }
    out
}

/// `path` with its nearest existing ancestor canonicalized, so a symlink
/// into the machine area is judged by where it lands, not its spelling.
fn effective_absolute(path: &Path) -> PathBuf {
    let lexical = lexical_absolute(path);
    let mut ancestor = lexical.as_path();
    loop {
        if let Ok(canon) = std::fs::canonicalize(ancestor) {
            let rest = lexical.strip_prefix(ancestor).unwrap_or(Path::new(""));
            return canon.join(rest);
        }
        match ancestor.parent() {
            Some(parent) => ancestor = parent,
            None => return lexical,
        }
    }
}

/// The machine entry `path` belongs to, when it is `~/.oopbot/<entry>`
/// or anything under it. Judged both lexically (a write target that
/// does not exist yet, spelled through `..`) and effectively (a symlink
/// landing inside), against the canonical home where it exists.
pub(crate) fn machine_entry_for(path: &Path, home: &Path) -> Option<&'static str> {
    if home.as_os_str().is_empty() {
        return None;
    }
    let home_canon = std::fs::canonicalize(home).unwrap_or_else(|_| lexical_absolute(home));
    for candidate in [lexical_absolute(path), effective_absolute(path)] {
        for base in [lexical_absolute(home), home_canon.clone()] {
            let Ok(rel) = candidate.strip_prefix(base.join(".oopbot")) else {
                continue;
            };
            if let Some(first) = rel.components().next() {
                if let Component::Normal(name) = first {
                    let name = name.to_string_lossy();
                    if let Some(entry) = MACHINE_ENTRIES.iter().find(|e| **e == name) {
                        return Some(entry);
                    }
                    if is_machine_entry_name(&name) {
                        return Some("acp-schedules socket");
                    }
                }
            }
        }
    }
    None
}

/// Whether `path` is the OOPBoT home itself (`~/.oopbot`), lexically or
/// through a symlink — listings of it hide the machine entries.
pub(crate) fn is_oopbot_home(path: &Path, home: &Path) -> bool {
    if home.as_os_str().is_empty() {
        return false;
    }
    let home_canon = std::fs::canonicalize(home).unwrap_or_else(|_| lexical_absolute(home));
    [lexical_absolute(path), effective_absolute(path)]
        .iter()
        .any(|candidate| {
            *candidate == lexical_absolute(home).join(".oopbot")
                || *candidate == home_canon.join(".oopbot")
        })
}

/// The refusal an agent tool returns for a machine-owned path: it names
/// the entry and the sanctioned route (the app's own settings/session
/// surfaces), never the file's contents.
pub(crate) fn machine_refusal(entry: &str) -> String {
    format!(
        "~/.oopbot/{entry} is OOPBoT's own machine file: agents cannot read or edit it. \
         Use the app's settings/session surfaces instead; user-owned home files \
         (workspace/, memori/, the root .md files) stay open."
    )
}

/// Whether a shell command mentions a machine-owned path, in any common
/// spelling (`~/.oopbot/auth.json`, `$HOME/.oopbot/sessions/…`, a bare
/// `.oopbot/settings.json`). Shell cannot be path-guarded like the file
/// tools, so a mention makes the command confirmation-gated instead of
/// silently allowed.
pub(crate) fn shell_mentions_machine_path(command: &str) -> bool {
    let normalized = command.replace('\\', "/");
    MACHINE_ENTRIES
        .iter()
        .any(|entry| normalized.contains(&format!(".oopbot/{entry}")))
        || normalized.contains(".oopbot/acp-schedules-")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home_with_machine(tag: &str) -> PathBuf {
        let home =
            std::env::temp_dir().join(format!("oopbot-machine-home-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join(".oopbot/sessions")).unwrap();
        std::fs::create_dir_all(home.join(".oopbot/workspace")).unwrap();
        std::fs::write(home.join(".oopbot/auth.json"), "{}").unwrap();
        home
    }

    #[test]
    fn machine_paths_are_named_and_user_paths_are_open() {
        let home = home_with_machine("paths");
        let root = home.join(".oopbot");
        assert_eq!(
            machine_entry_for(&root.join("auth.json"), &home),
            Some("auth.json")
        );
        assert_eq!(
            machine_entry_for(&root.join("sessions/chat.jsonl"), &home),
            Some("sessions")
        );
        assert_eq!(
            machine_entry_for(&root.join("workspace/../settings.json"), &home),
            Some("settings.json")
        );
        assert_eq!(machine_entry_for(&root.join("workspace"), &home), None);
        assert_eq!(machine_entry_for(&root.join("MEMORY.md"), &home), None);
        assert_eq!(machine_entry_for(&root, &home), None);
        assert!(is_oopbot_home(&root, &home));
        assert!(!is_oopbot_home(&root.join("workspace"), &home));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_into_machine_area_is_judged_by_landing() {
        let home = home_with_machine("symlink");
        let link = home.join("innocent.json");
        std::os::unix::fs::symlink(home.join(".oopbot/auth.json"), &link).unwrap();
        assert_eq!(machine_entry_for(&link, &home), Some("auth.json"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn shell_mentions_are_detected() {
        assert!(shell_mentions_machine_path("cat ~/.oopbot/auth.json"));
        assert!(shell_mentions_machine_path("rm -rf $HOME/.oopbot/sessions"));
        assert!(!shell_mentions_machine_path("ls ~/.oopbot/workspace"));
        assert!(!shell_mentions_machine_path("cat auth.json"));
    }
}
