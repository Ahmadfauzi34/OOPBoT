//! Search family: capped name/content substring search.

use super::super::browse_files::{rel_join, FilesErr};
use super::common::{canonical_root, refused};
use crate::common::machine_home::is_machine_entry_name;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Search bounds (grill condition 8): at most this many results, entries
/// visited, and wall time per search; hitting any bound answers with
/// `truncated: true` rather than walking a huge tree to the end.
const SEARCH_RESULT_CAP: usize = 200;
const SEARCH_VISIT_CAP: usize = 20_000;
const SEARCH_BUDGET: std::time::Duration = std::time::Duration::from_secs(5);
const SEARCH_CONTENT_LIMIT: u64 = 2 * 1024 * 1024;

pub(in super::super) struct SearchLimits {
    pub(in super::super) results: usize,
    pub(in super::super) visits: usize,
    pub(in super::super) budget: std::time::Duration,
}

/// `oopbot_files_search`: name or content substring search under the root,
/// case-insensitive. The walk never follows a symlink out of the root
/// (such entries are skipped whole, as in listings), never descends into
/// a symlinked folder, and skips the trash area. Content mode reads only
/// regular text files up to [SEARCH_CONTENT_LIMIT] — binary, special, and
/// linked files are skipped, never opened. Results are root-relative
/// paths with kind, plus the first matching line in content mode.
pub(in super::super) fn search(req: &Value, root: &str) -> Result<Value, FilesErr> {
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

pub(in super::super) fn search_with_limits(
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
            // The machine-owned ~/.oopbot/system/ folder (and legacy root
            // entries) are invisible to search too: neither named nor
            // content-read, whichever root reached them. data/results
            // stays searchable for the owner.
            if dir.file_name().is_some_and(|n| n == ".oopbot") && is_machine_entry_name(&name) {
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
    if !super::super::browse_files::is_probably_text(&bytes) {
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
