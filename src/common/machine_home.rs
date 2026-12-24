//! Machine-owned area of OOPBoT's home (`~/.oopbot`): the `system/`
//! folder, plus — for one transition release — the legacy machine
//! entries still sitting at the root.
//!
//! The home doubles as the engine config dir. Machine entries
//! (credentials `auth.json`, engine config `settings.json` /
//! `models.json`, session transcripts `sessions/`, installed
//! `engines/` / `extensions/` / `bin/`, …) now live under
//! `<config>/system/` (see `system_dir`), beside the user-owned
//! furniture (`workspace/`, `memori/`, the root `.md` files, `data/`).
//! The folder boundary is the guard: anything under `system/` is
//! machine-owned, so a new machine entry born there is closed without
//! joining a name list. The legacy root names stay guarded until the
//! transition fallback is retired, because an old-version process can
//! still write them at the root between starts. `extensions/` and
//! `bin/` are closed in full with no exception — both are code the
//! machine runs. `data/results/` (and `data/log/`) deliberately stay
//! outside `system/` so the owner keeps inspecting receipts in the
//! Explorer, but they are closed to the agent's direct access: the
//! only agent route is the per-chat-scoped `recall_get`. The app
//! itself keeps full access through its own host operations (auth
//! status, session listing), which never pass through here.

use std::path::{Component, Path, PathBuf};

/// Legacy root entries of `~/.oopbot` owned by the machine, files and
/// folders alike; anything under a listed folder is machine-owned
/// too. These names are the transition list: new machine entries are
/// born in `system/` and need no entry here. The list retires with
/// the root read fallback, one release after the migration.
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

/// Whether a single root entry name is machine-owned: the `system/`
/// folder itself, a legacy transition name, or a transient ACP
/// schedule socket (`acp-schedules-<pid>-<seq>.sock`, root-born only
/// from an old-version process; new sockets live in `system/`).
pub(crate) fn is_machine_entry_name(name: &str) -> bool {
    name == crate::common::system_dir::SYSTEM_DIR_NAME
        || MACHINE_ENTRIES.contains(&name)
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

/// The machine entry `path` belongs to under one machine root (the
/// home `~/.oopbot`, or a custom `OOPBOT_CONFIG_DIR`): `<root>/<entry>`
/// or anything under it. Judged both lexically (a write target that
/// does not exist yet, spelled through `..`) and effectively (a symlink
/// landing inside), against the canonical root where it exists.
fn machine_entry_under(path: &Path, root: &Path) -> Option<&'static str> {
    if root.as_os_str().is_empty() {
        return None;
    }
    let root_canon = std::fs::canonicalize(root).unwrap_or_else(|_| lexical_absolute(root));
    for candidate in [lexical_absolute(path), effective_absolute(path)] {
        for base in [lexical_absolute(root), root_canon.clone()] {
            let Ok(rel) = candidate.strip_prefix(&base) else {
                continue;
            };
            if let Some(Component::Normal(name)) = rel.components().next() {
                let name = name.to_string_lossy();
                // The folder boundary: anything under system/ is
                // machine-owned, listed or not.
                if name == crate::common::system_dir::SYSTEM_DIR_NAME {
                    return Some("system");
                }
                if let Some(entry) = MACHINE_ENTRIES.iter().find(|e| **e == name) {
                    return Some(entry);
                }
                if is_machine_entry_name(&name) {
                    return Some("acp-schedules socket");
                }
            }
        }
    }
    None
}

/// The machine entry `path` belongs to in the home (`~/.oopbot`), if any.
pub(crate) fn machine_entry_for(path: &Path, home: &Path) -> Option<&'static str> {
    if home.as_os_str().is_empty() {
        return None;
    }
    machine_entry_under(path, &home.join(".oopbot"))
}

/// The machine entry `path` belongs to, judging the home and the
/// effective config dir (`OOPBOT_CONFIG_DIR` when set elsewhere) alike:
/// a custom config dir holds the same auth/settings/models/sessions,
/// so the guard follows it instead of only watching `~/.oopbot`.
pub(crate) fn machine_entry_for_roots(
    path: &Path,
    home: &Path,
    config_dir: Option<&Path>,
) -> Option<&'static str> {
    machine_entry_for(path, home)
        .or_else(|| config_dir.and_then(|dir| machine_entry_under(path, dir)))
}

/// The agent-closed `data/` folder `path` belongs to under one root:
/// `data/results/` or `data/log/`. These stay visible to the owner in
/// the Explorer (they are the owner's record), so this is judged only
/// for the agent's own tools, never for Explorer operations: a direct
/// agent read of `data/results/` would bypass `recall_get`'s per-chat
/// scope and expose another chat's receipts (raw tool output, possibly
/// secrets). Judged lexically and effectively (symlink landing),
/// exactly like the machine entries.
fn data_closed_under(path: &Path, root: &Path) -> Option<&'static str> {
    if root.as_os_str().is_empty() {
        return None;
    }
    let root_canon = std::fs::canonicalize(root).unwrap_or_else(|_| lexical_absolute(root));
    for candidate in [lexical_absolute(path), effective_absolute(path)] {
        for base in [lexical_absolute(root), root_canon.clone()] {
            let Ok(rel) = candidate.strip_prefix(&base) else {
                continue;
            };
            let mut components = rel.components();
            let (Some(Component::Normal(data)), Some(Component::Normal(name))) =
                (components.next(), components.next())
            else {
                continue;
            };
            if data == "data" && name == "results" {
                return Some("data/results");
            }
            if data == "data" && name == "log" {
                return Some("data/log");
            }
        }
    }
    None
}

/// The entry an agent file tool must refuse `path` for: a machine
/// entry (`system/…` or a legacy root name) or an agent-closed
/// `data/results/` / `data/log/` path, judging the home and the
/// effective config dir alike.
pub(crate) fn agent_closed_entry_for_roots(
    path: &Path,
    home: &Path,
    config_dir: Option<&Path>,
) -> Option<&'static str> {
    machine_entry_for_roots(path, home, config_dir).or_else(|| {
        let home_root = home.join(".oopbot");
        data_closed_under(path, &home_root)
            .or_else(|| config_dir.and_then(|dir| data_closed_under(path, dir)))
    })
}

/// Whether `path` is the `data/` folder of a machine root itself, so
/// an agent listing of it hides `results/` and `log/` instead of
/// naming what it may not open.
pub(crate) fn is_agent_data_dir_roots(path: &Path, home: &Path, config_dir: Option<&Path>) -> bool {
    let home_data = home.join(".oopbot").join("data");
    is_machine_root(path, &home_data)
        || config_dir.is_some_and(|dir| is_machine_root(path, &dir.join("data")))
}

/// The effective config dir from the environment, mirroring the RPC/host
/// resolution: `OOPBOT_CONFIG_DIR` when set non-empty, else `None` (the
/// `~/.oopbot` default is already judged through the home).
pub(crate) fn config_dir_from_env() -> Option<PathBuf> {
    std::env::var_os("OOPBOT_CONFIG_DIR")
        .map(PathBuf::from)
        .filter(|dir| !dir.to_string_lossy().trim().is_empty())
}

/// Whether `path` is one machine root itself, lexically or through a
/// symlink — listings of it hide the machine entries.
fn is_machine_root(path: &Path, root: &Path) -> bool {
    if root.as_os_str().is_empty() {
        return false;
    }
    let root_canon = std::fs::canonicalize(root).unwrap_or_else(|_| lexical_absolute(root));
    [lexical_absolute(path), effective_absolute(path)]
        .iter()
        .any(|candidate| *candidate == lexical_absolute(root) || *candidate == root_canon)
}

/// Whether `path` is the OOPBoT home itself (`~/.oopbot`).
pub(crate) fn is_oopbot_home(path: &Path, home: &Path) -> bool {
    !home.as_os_str().is_empty() && is_machine_root(path, &home.join(".oopbot"))
}

/// Whether `path` is the home or the effective config dir itself.
pub(crate) fn is_machine_home_roots(path: &Path, home: &Path, config_dir: Option<&Path>) -> bool {
    is_oopbot_home(path, home) || config_dir.is_some_and(|dir| is_machine_root(path, dir))
}

/// The refusal an agent tool returns for a machine-owned path: it names
/// the entry and the sanctioned route (the app's own settings/session
/// surfaces), never the file's contents.
pub(crate) fn machine_refusal(entry: &str) -> String {
    if entry == "data/results" || entry == "data/log" {
        return format!(
            "The {entry} folder in OOPBoT's home is closed to direct agent access: \
             receipts are read through recall_get, scoped to this chat. The owner \
             can still inspect them in the Explorer."
        );
    }
    format!(
        "The {entry} entry in OOPBoT's home/config dir is a machine file: agents \
         cannot read or edit it. Use the app's settings/session surfaces instead; \
         user-owned home files (workspace/, memori/, the root .md files) stay open."
    )
}

/// Whether a shell command mentions a machine-owned path. Shell cannot
/// be path-guarded like the file tools, so a mention makes the command
/// confirmation-gated instead of silently allowed. The gate is wide:
/// naming `.oopbot` or `OOPBOT_CONFIG_DIR` at all counts, unless every
/// mention is spelled as an exact user-owned path — `workspace/…`,
/// `memori/…`, a root `.md` file, or `data/results/…` under the home /
/// `$OOPBOT_CONFIG_DIR` — and the command carries no machine entry name
/// and no expansion that could rewrite the spelling (ANSI-C `$'…'`,
/// brace `{a,b}`, parameter `${x:-…}` / `$x`, command substitution,
/// glob). Entry names need not sit beside the root (`cd ~/.oopbot &&
/// cat auth.json`, `D=$HOME/.oopbot; cat $D/auth.json`), a bare listing
/// of the home counts (`ls ~/.oopbot`), and a parent-relative entry
/// counts (`cat ../auth.json` from the pinned workspace). Quotes and
/// backslash escapes are normalized away before scanning, so splitting
/// a name with them (`~/.oopbot/'auth'.json`, `~/.oopbot/auth\.json`)
/// does not slip past. Honest bound: a command that builds the path
/// without ever spelling `.oopbot` or `OOPBOT_CONFIG_DIR` (string
/// construction, decoding, a variable set in an earlier command) cannot
/// be caught by mention scanning — the file tools refuse outright, the
/// shell gate only makes the spelled-out cases the user's decision.
pub(crate) fn shell_mentions_machine_path(command: &str) -> bool {
    // ANSI-C quoting, locale strings, and backticks can rewrite a
    // spelling after quote normalization erases their markers, so their
    // mere presence disqualifies the safe-path exception below.
    let quote_expansion =
        command.contains("$'") || command.contains("$\"") || command.contains('`');
    shell_scan_variants(command)
        .iter()
        .any(|normalized| shell_scan_normalized(normalized, quote_expansion))
}

/// Spellings of `command` with shell quoting removed, for mention
/// scanning. Quotes (`'`, `"`, backtick) drop out entirely, joining the
/// fragments they split (`'auth'.json` → `auth.json`). A backslash is
/// ambiguous — path separator in one spelling, escape in another
/// (`.oopbot\auth.json` vs `auth\.json`) — so both readings are
/// produced and either one gating is enough.
fn shell_scan_variants(command: &str) -> [String; 2] {
    let unquoted: String = command
        .chars()
        .filter(|c| !matches!(c, '\'' | '"' | '`'))
        .collect();
    let separator = unquoted.replace('\\', "/");
    let mut escaped = String::with_capacity(unquoted.len());
    let mut chars = unquoted.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            // `\x` spells literal `x` in shell; keep only `x`.
            if let Some(next) = chars.next() {
                escaped.push(next);
            }
        } else {
            escaped.push(c);
        }
    }
    [separator, escaped]
}

fn shell_scan_normalized(normalized: &str, quote_expansion: bool) -> bool {
    // Parent-relative entry, e.g. cwd ~/.oopbot/workspace + ../auth.json,
    // ../system/…, or ../data/results/….
    if MACHINE_ENTRIES
        .iter()
        .any(|entry| normalized.contains(&format!("../{entry}")))
        || normalized.contains("../acp-schedules-")
        || normalized.contains("../system")
        || normalized.contains("../data/results")
        || normalized.contains("../data/log")
    {
        return true;
    }
    if !normalized.contains(".oopbot") && !normalized.contains("OOPBOT_CONFIG_DIR") {
        return false;
    }
    // The safe-path exception is narrow: no machine entry named anywhere
    // (token-bounded so `attempt`/`binary` do not trip `tmp`/`bin`), no
    // expansion that could rewrite the spelling, and every root mention
    // spelled as an exact user-owned path. Anything else gates.
    if quote_expansion
        || MACHINE_ENTRIES
            .iter()
            .any(|entry| contains_entry_token(normalized, entry))
        || normalized.contains("acp-schedules-")
        || has_disqualifying_expansion(normalized)
    {
        return true;
    }
    !root_mentions_are_safe_paths(normalized)
}

/// Expansion that could rewrite a spelled path before the shell runs it:
/// glob metacharacters, brace expansion, command substitution, and any
/// `$` expansion other than the plain root spellings `$HOME` /
/// `${HOME}` / `$OOPBOT_CONFIG_DIR` / `${OOPBOT_CONFIG_DIR}` (so
/// `${x:-auth.json}`, `${f:0:4}`, `$D`, `$$` all disqualify), plus a
/// `~user` / `~+` / `~-` tilde at a token start.
fn has_disqualifying_expansion(normalized: &str) -> bool {
    if normalized.contains(['*', '?', '[']) || normalized.contains("$(") {
        return true;
    }
    let braceless = normalized
        .replace("${HOME}", "")
        .replace("${OOPBOT_CONFIG_DIR}", "");
    if braceless.contains(['{', '}']) {
        return true;
    }
    for (idx, _) in normalized.match_indices('$') {
        let rest = &normalized[idx + 1..];
        let plain = ["{HOME}", "{OOPBOT_CONFIG_DIR}", "HOME", "OOPBOT_CONFIG_DIR"]
            .iter()
            .any(|name| {
                rest.starts_with(name)
                    && rest[name.len()..]
                        .chars()
                        .next()
                        .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
            });
        if !plain {
            return true;
        }
    }
    normalized.match_indices('~').any(|(idx, _)| {
        let at_token_start = normalized[..idx]
            .chars()
            .next_back()
            .is_none_or(|c| matches!(c, ' ' | '\t' | '\n' | ';' | '|' | '&' | '=' | ':' | '('));
        at_token_start
            && normalized[idx + 1..]
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '+' | '-'))
    })
}

/// Whether every `.oopbot` / `OOPBOT_CONFIG_DIR` mention is spelled as
/// an exact user-owned path. A bare root (`ls ~/.oopbot`), a sibling
/// lookalike (`~/.oopbot/workspace2`), `data/` (receipts are
/// `recall_get`-only for the agent), and a bare `OOPBOT_CONFIG_DIR`
/// word all fail.
fn root_mentions_are_safe_paths(normalized: &str) -> bool {
    for (idx, _) in normalized.match_indices(".oopbot") {
        let before_ok = normalized[..idx].chars().next_back().is_none_or(|c| {
            matches!(c, '/' | ' ' | '\t' | '\n' | ';' | '|' | '&' | '=' | ':' | '(')
        });
        if !before_ok || !safe_root_suffix(&normalized[idx + ".oopbot".len()..]) {
            return false;
        }
    }
    for (idx, _) in normalized.match_indices("OOPBOT_CONFIG_DIR") {
        let before = &normalized[..idx];
        if !before.ends_with('$') && !before.ends_with("${") {
            return false;
        }
        let rest = &normalized[idx + "OOPBOT_CONFIG_DIR".len()..];
        let rest = rest.strip_prefix('}').unwrap_or(rest);
        if !safe_root_suffix(rest) {
            return false;
        }
    }
    true
}

/// Whether the path token starting at `rest` (the spelling right after
/// a root mention) is exactly a user-owned home path: `/workspace` or
/// `/memori`, each optionally followed by plain subpath segments, or
/// one root `/<name>.md` file. `..`/`.` segments and lookalike
/// prefixes (`/workspace2`, `/MEMORY.md5`) fail, and so does every
/// `data/…` spelling: `data/results/` is closed to the agent.
fn safe_root_suffix(rest: &str) -> bool {
    let token_end = rest
        .find(|c| matches!(c, ' ' | '\t' | '\n' | ';' | '|' | '&' | '<' | '>' | '(' | ')'))
        .unwrap_or(rest.len());
    let token = &rest[..token_end];
    for prefix in ["/workspace", "/memori"] {
        if token == prefix {
            return true;
        }
        if let Some(sub) = token.strip_prefix(prefix).and_then(|s| s.strip_prefix('/')) {
            return sub
                .split('/')
                .all(|segment| segment != ".." && segment != ".");
        }
    }
    // One root .md file: single segment, non-hidden name.
    token.len() > "/.md".len()
        && token.starts_with('/')
        && !token[1..].contains('/')
        && !token[1..].starts_with('.')
        && token.ends_with(".md")
}

/// Whether `entry` occurs in `text` as a path-ish token: not glued to a
/// letter/digit/underscore on either side (`/auth.json`, `'sessions/'`,
/// `../.env` count; `attempt`, `binary`, `auth.json5` do not).
fn contains_entry_token(text: &str, entry: &str) -> bool {
    text.match_indices(entry).any(|(idx, _)| {
        let before_ok = text[..idx]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
        let after_ok = text[idx + entry.len()..]
            .chars()
            .next()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
        before_ok && after_ok
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home_with_machine(tag: &str) -> PathBuf {
        let home =
            std::env::temp_dir().join(format!("oopbot-machine-home-test-{tag}-{}", std::process::id()));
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
    fn custom_config_dir_is_guarded_like_the_home() {
        let home = home_with_machine("config");
        let config = home.join("elsewhere-config");
        std::fs::create_dir_all(config.join("sessions")).unwrap();
        std::fs::write(config.join("auth.json"), "{}").unwrap();
        // Without the config root the custom dir is open (the old hole);
        // with it, the same entries are refused and listings hide them.
        assert_eq!(machine_entry_for(&config.join("auth.json"), &home), None);
        assert_eq!(
            machine_entry_for_roots(&config.join("auth.json"), &home, Some(&config)),
            Some("auth.json")
        );
        assert_eq!(
            machine_entry_for_roots(&config.join("sessions/x.jsonl"), &home, Some(&config)),
            Some("sessions")
        );
        assert_eq!(
            machine_entry_for_roots(&config.join("workspace"), &home, Some(&config)),
            None
        );
        assert!(is_machine_home_roots(&config, &home, Some(&config)));
        assert!(is_machine_home_roots(
            &home.join(".oopbot"),
            &home,
            Some(&config)
        ));
        let _ = std::fs::remove_dir_all(&home);
    }

    /// Falsifier 6 + 11 + 12 (guard half): anything under `system/` —
    /// including a brand-new entry no list names, and `extensions/` /
    /// `bin/` in full — is machine-owned; `data/results/` is closed to
    /// the agent but is not a machine entry, so the Explorer (which
    /// judges only machine entries) still shows it to the owner.
    #[test]
    fn system_folder_boundary_and_data_results_agent_closure() {
        let home = home_with_machine("system-boundary");
        let root = home.join(".oopbot");
        std::fs::create_dir_all(root.join("system/extensions/ext")).unwrap();
        std::fs::create_dir_all(root.join("system/bin")).unwrap();
        std::fs::create_dir_all(root.join("data/results/scope")).unwrap();
        std::fs::write(root.join("system/auth.json"), "{}").unwrap();
        std::fs::write(root.join("system/brand-new-entry.json"), "{}").unwrap();
        std::fs::write(root.join("data/results/scope/r.json"), "{}").unwrap();

        assert_eq!(
            machine_entry_for(&root.join("system/auth.json"), &home),
            Some("system")
        );
        assert_eq!(
            machine_entry_for(&root.join("system/brand-new-entry.json"), &home),
            Some("system"),
            "new machine entry closed by the folder boundary, no list entry"
        );
        assert_eq!(
            machine_entry_for(&root.join("system/extensions/ext/index.js"), &home),
            Some("system")
        );
        assert_eq!(
            machine_entry_for(&root.join("system/bin/helper"), &home),
            Some("system")
        );
        assert!(is_machine_entry_name("system"));
        // Legacy root names stay guarded during the transition.
        assert_eq!(
            machine_entry_for(&root.join("auth.json"), &home),
            Some("auth.json")
        );
        // data/results: not machine (Explorer shows it), agent-closed.
        assert_eq!(
            machine_entry_for(&root.join("data/results/scope/r.json"), &home),
            None
        );
        assert_eq!(
            agent_closed_entry_for_roots(&root.join("data/results/scope/r.json"), &home, None),
            Some("data/results")
        );
        assert_eq!(
            agent_closed_entry_for_roots(&root.join("data/log/events.jsonl"), &home, None),
            Some("data/log")
        );
        assert_eq!(
            agent_closed_entry_for_roots(&root.join("data/README.md"), &home, None),
            None
        );
        assert!(is_agent_data_dir_roots(&root.join("data"), &home, None));
        #[cfg(unix)]
        {
            let link = home.join("innocent-results");
            std::os::unix::fs::symlink(root.join("data/results"), &link).unwrap();
            assert_eq!(
                agent_closed_entry_for_roots(&link.join("scope/r.json"), &home, None),
                Some("data/results"),
                "symlink into data/results judged by landing"
            );
            let sys_link = home.join("innocent-system.json");
            std::os::unix::fs::symlink(root.join("system/auth.json"), &sys_link).unwrap();
            assert_eq!(machine_entry_for(&sys_link, &home), Some("system"));
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn shell_mentions_are_detected() {
        assert!(shell_mentions_machine_path("cat ~/.oopbot/auth.json"));
        assert!(shell_mentions_machine_path("rm -rf $HOME/.oopbot/sessions"));
        assert!(!shell_mentions_machine_path("ls ~/.oopbot/workspace"));
        assert!(!shell_mentions_machine_path("cat auth.json"));
        // Auditor probes: split spellings must still gate.
        assert!(shell_mentions_machine_path("cd ~/.oopbot && cat auth.json"));
        assert!(shell_mentions_machine_path("cat ~/.oopbot/*.json"));
        assert!(shell_mentions_machine_path("cat ~/.oopbot/a*.json"));
        assert!(shell_mentions_machine_path(
            "D=$HOME/.oopbot; cat $D/auth.json"
        ));
        assert!(shell_mentions_machine_path("cat ../auth.json"));
        assert!(shell_mentions_machine_path(
            "python3 -c \"open('/x/.oopbot/'+'auth.json')\""
        ));
        assert!(!shell_mentions_machine_path("ls ~/.oopbot/memori"));
        assert!(!shell_mentions_machine_path("cat ../MEMORY.md"));
        assert!(!shell_mentions_machine_path(
            "ls ~/.oopbot/workspace && echo attempt binary"
        ));
        // Auditor probes, round two: quotes/escapes splitting the entry
        // name, and the config dir named through its env var, must gate.
        assert!(shell_mentions_machine_path("cat ~/.oopbot/'auth'.json"));
        assert!(shell_mentions_machine_path("cat ~/.oopbot/\"auth\".json"));
        assert!(shell_mentions_machine_path("cat ~/.oopbot/auth\\.json"));
        assert!(shell_mentions_machine_path("cat ~/.oopbot/'sessions'/x.jsonl"));
        assert!(shell_mentions_machine_path("cat ../'auth'.json"));
        assert!(shell_mentions_machine_path(
            "cat $OOPBOT_CONFIG_DIR/auth.json"
        ));
        assert!(shell_mentions_machine_path(
            "cat ${OOPBOT_CONFIG_DIR}/auth.json"
        ));
        assert!(shell_mentions_machine_path(
            "cat \"$OOPBOT_CONFIG_DIR\"/'auth'.json"
        ));
        assert!(shell_mentions_machine_path("cat $OOPBOT_CONFIG_DIR/*.json"));
        assert!(shell_mentions_machine_path(
            "cat ${OOPBOT_CONFIG_DIR}/a*.json"
        ));
        // User-owned spellings stay ungated, quoted or via the env var.
        assert!(!shell_mentions_machine_path("cat ~/.oopbot/'MEMORY'.md"));
        assert!(!shell_mentions_machine_path(
            "ls $OOPBOT_CONFIG_DIR/workspace"
        ));
        assert!(!shell_mentions_machine_path(
            "cat ${OOPBOT_CONFIG_DIR}/MEMORY.md"
        ));
        assert!(!shell_mentions_machine_path("echo 'auth' is a word"));
        // Wide gate: any root mention gates unless every mention is an
        // exact user-owned path with no machine token and no expansion.
        assert!(shell_mentions_machine_path("ls ~/.oopbot"));
        assert!(shell_mentions_machine_path("ls $OOPBOT_CONFIG_DIR"));
        assert!(shell_mentions_machine_path("echo .oopbot"));
        assert!(shell_mentions_machine_path("ls ~/.oopbot/data"));
        assert!(shell_mentions_machine_path("ls ~/.oopbot/data/log"));
        assert!(shell_mentions_machine_path("ls ~/.oopbot/workspace2"));
        assert!(shell_mentions_machine_path("ls ~/.oopbot/data/results2"));
        assert!(shell_mentions_machine_path("cat ~/.oopbot/MEMORY.md5"));
        assert!(shell_mentions_machine_path(
            "ls ~/.oopbot/workspace ~/.oopbot"
        ));
        assert!(shell_mentions_machine_path(
            "cat ~/.oopbot/workspace/../MEMORY.md"
        ));
        assert!(!shell_mentions_machine_path(
            "ls ~/.oopbot/workspace/project ~/.oopbot/memori/harian"
        ));
        // data/results is recall_get-only for the agent now: naming it
        // gates, in every spelling.
        assert!(shell_mentions_machine_path(
            "cat ~/.oopbot/data/results/receipt.json"
        ));
        assert!(shell_mentions_machine_path("cat ../data/results/r.json"));
        assert!(shell_mentions_machine_path("ls ~/.oopbot/data/log"));
        assert!(shell_mentions_machine_path(
            "cat ~/.oopbot/system/auth.json"
        ));
        assert!(shell_mentions_machine_path(
            "cat ~/.oopbot/system/extensions/ext/index.js"
        ));
        assert!(shell_mentions_machine_path("cat ../system/auth.json"));
        assert!(shell_mentions_machine_path(
            "ls $OOPBOT_CONFIG_DIR/system/bin"
        ));
        assert!(!shell_mentions_machine_path(
            "cat ${HOME}/.oopbot/USER.md && ls $OOPBOT_CONFIG_DIR/memori"
        ));
        // Expansion probes: ANSI-C, brace, and parameter spellings that
        // build a machine entry (or rewrite a safe-looking path) gate.
        assert!(shell_mentions_machine_path(
            "cat ~/.oopbot/$'\\x61uth.json'"
        ));
        assert!(shell_mentions_machine_path("cat $'.oopbot/auth.json'"));
        assert!(shell_mentions_machine_path(
            "ls ~/.oopbot/workspace/$'file'"
        ));
        assert!(shell_mentions_machine_path(
            "cat ~/.oopbot/{auth,settings}.json"
        ));
        assert!(shell_mentions_machine_path("cat ~/.oopbot/auth.{json,}"));
        assert!(shell_mentions_machine_path(
            "ls ~/.oopbot/{workspace,memori}"
        ));
        assert!(shell_mentions_machine_path(
            "cat ~/.oopbot/${f:-auth.json}"
        ));
        assert!(shell_mentions_machine_path(
            "cat ~/.oopbot/${f:0:4}.json"
        ));
        assert!(shell_mentions_machine_path(
            "cat ${OOPBOT_CONFIG_DIR:-$HOME/.oopbot}/workspace"
        ));
        assert!(shell_mentions_machine_path(
            "ls ~/.oopbot/workspace/$file"
        ));
        assert!(shell_mentions_machine_path(
            "ls ~/.oopbot/workspace/*.md"
        ));
        assert!(shell_mentions_machine_path(
            "cat $(echo ~/.oopbot/MEMORY.md)"
        ));
    }
}
