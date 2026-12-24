//! Files-family host tests: files loop/root allowlist, create/rename,
//! editor write, trash/restore/purge/transfer, chunked transfer, search.
//! Moved verbatim from `super` (tests.rs) in the P2 maintenance split;
//! mixed-family tests (browse/attachments + files) stay in `super`.

use crate::common::time::epoch_ms;
use std::io::Cursor;

use super::super::*;

#[test]
fn test_run_files_loop_list_and_read() {
    let temp_dir = std::env::temp_dir().join(format!("oopbot_files_{}", epoch_ms()));
    let file_path = temp_dir.join("hello.txt");
    let _ = std::fs::create_dir_all(&temp_dir);
    let _ = std::fs::write(&file_path, "Hello Native Files!");

    let input = format!(
        "{{\"type\":\"oopbot_files_list\",\"id\":10,\"root\":\"{}\",\"path\":\".\"}}\n\
         {{\"type\":\"oopbot_files_read\",\"id\":11,\"root\":\"{}\",\"path\":\"hello.txt\"}}\n\
         {{\"type\":\"oopbot_files_mkdir\",\"id\":12,\"root\":\"{}\",\"path\":\".\",\"name\":\"new_dir\"}}\n",
        temp_dir.to_string_lossy(),
        temp_dir.to_string_lossy(),
        temp_dir.to_string_lossy(),
    );
    let cursor = Cursor::new(input.into_bytes());
    let mut output = Vec::new();

    let res = run_files_loop(&temp_dir.to_string_lossy(), cursor, &mut output);
    assert!(res.is_ok());

    let out_str = String::from_utf8_lossy(&output);
    assert!(out_str.contains("oopbot_files_ready"));
    assert!(out_str.contains("oopbot_files_listing"));
    assert!(out_str.contains("hello.txt"));
    assert!(out_str.contains("oopbot_files_file"));
    assert!(out_str.contains("Hello Native Files!"));
    assert!(out_str.contains("oopbot_files_made"));
    assert!(out_str.contains("new_dir"));
    assert!(temp_dir.join("new_dir").is_dir());

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_files_root_allowlist_home_and_refusals() {
    let base = std::env::temp_dir().join(format!("oopbot_files_home_{}", epoch_ms()));
    let home = base.join("home");
    let outside = base.join("outside");
    std::fs::create_dir_all(home.join("sub")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(home.join("note.txt"), "home note").unwrap();
    std::fs::write(outside.join("secret.txt"), "secret").unwrap();
    let home_str = home.to_string_lossy();
    let outside_str = outside.to_string_lossy();
    let reqs = format!(
        "{{\"type\":\"oopbot_files_list\",\"id\":1,\"rootKind\":\"home\",\"path\":\".\"}}\n\
         {{\"type\":\"oopbot_files_read\",\"id\":2,\"rootKind\":\"home\",\"path\":\"note.txt\"}}\n\
         {{\"type\":\"oopbot_files_list\",\"id\":3,\"rootKind\":\"system\",\"root\":\"/\",\"path\":\".\"}}\n\
         {{\"type\":\"oopbot_files_list\",\"id\":4,\"rootKind\":\"home\",\"root\":\"{}\",\"path\":\".\"}}\n\
         {{\"type\":\"oopbot_files_read\",\"id\":5,\"rootKind\":\"home\",\"path\":\"../outside/secret.txt\"}}\n\
         {{\"type\":\"oopbot_files_mkdir\",\"id\":6,\"rootKind\":\"home\",\"path\":\"sub\",\"name\":\"made\"}}\n\
         {{\"type\":\"oopbot_files_mkdir\",\"id\":7,\"rootKind\":\"home\",\"path\":\"../outside\",\"name\":\"bad\"}}\n",
        outside_str
    );
    let mut out = Vec::new();
    run_files_loop(&home_str, Cursor::new(reqs.into_bytes()), &mut out).unwrap();
    let lines: Vec<Value> = String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .collect();
    let by_id = |id: i64| lines.iter().find(|v| v["id"] == id).unwrap().clone();
    assert!(by_id(1)["entries"].as_array().unwrap().iter().any(|e| e["name"] == "note.txt"));
    assert_eq!(by_id(2)["content"], "home note");
    assert_eq!(by_id(3)["errorCode"], "outside_workspace");
    assert_eq!(by_id(4)["errorCode"], "outside_workspace");
    assert_eq!(by_id(5)["errorCode"], "outside_workspace");
    assert_eq!(by_id(6)["path"], "sub/made");
    assert!(home.join("sub/made").is_dir());
    assert_eq!(by_id(7)["errorCode"], "outside_workspace");
    assert!(!outside.join("bad").exists());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn test_files_create_and_rename_refusals() {
    let base = std::env::temp_dir().join(format!("oopbot_files_rename_{}", epoch_ms()));
    let home = base.join("home");
    let outside = base.join("outside");
    std::fs::create_dir_all(home.join("sub")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(home.join("note.txt"), "keep").unwrap();
    std::fs::write(home.join("taken.txt"), "taken").unwrap();
    std::fs::write(outside.join("secret.txt"), "secret").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(home.join("taken.txt"), home.join("link.txt")).unwrap();
    let home_str = home.to_string_lossy();
    // create ok, create overwrite, create traversal parent, create bad name,
    // rename ok in home, rename overwrite, rename symlink, rename traversal name,
    // rename traversal source, rename folder.
    let reqs = concat!(
        "{\"type\":\"oopbot_files_create\",\"id\":1,\"rootKind\":\"home\",\"path\":\"sub\",\"name\":\"new.txt\"}\n",
        "{\"type\":\"oopbot_files_create\",\"id\":2,\"rootKind\":\"home\",\"path\":\".\",\"name\":\"note.txt\"}\n",
        "{\"type\":\"oopbot_files_create\",\"id\":3,\"rootKind\":\"home\",\"path\":\"../outside\",\"name\":\"bad.txt\"}\n",
        "{\"type\":\"oopbot_files_create\",\"id\":4,\"rootKind\":\"home\",\"path\":\".\",\"name\":\"a/b.txt\"}\n",
        "{\"type\":\"oopbot_files_rename\",\"id\":5,\"rootKind\":\"home\",\"path\":\"note.txt\",\"name\":\"renamed.txt\"}\n",
        "{\"type\":\"oopbot_files_rename\",\"id\":6,\"rootKind\":\"home\",\"path\":\"renamed.txt\",\"name\":\"taken.txt\"}\n",
        "{\"type\":\"oopbot_files_rename\",\"id\":7,\"rootKind\":\"home\",\"path\":\"link.txt\",\"name\":\"moved.txt\"}\n",
        "{\"type\":\"oopbot_files_rename\",\"id\":8,\"rootKind\":\"home\",\"path\":\"taken.txt\",\"name\":\"../escape.txt\"}\n",
        "{\"type\":\"oopbot_files_rename\",\"id\":9,\"rootKind\":\"home\",\"path\":\"../outside/secret.txt\",\"name\":\"stolen.txt\"}\n",
        "{\"type\":\"oopbot_files_rename\",\"id\":10,\"rootKind\":\"home\",\"path\":\"sub\",\"name\":\"folder2\"}\n",
    );
    let mut out = Vec::new();
    run_files_loop(&home_str, Cursor::new(reqs.as_bytes().to_vec()), &mut out).unwrap();
    let lines: Vec<Value> = String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .collect();
    let by_id = |id: i64| lines.iter().find(|v| v["id"] == id).unwrap().clone();
    assert_eq!(by_id(1)["path"], "sub/new.txt");
    assert_eq!(by_id(2)["errorCode"], "files_name_taken");
    assert_eq!(by_id(3)["errorCode"], "outside_workspace");
    assert!(!outside.join("bad.txt").exists());
    assert_eq!(by_id(4)["errorCode"], "files_name_invalid");
    assert_eq!(by_id(5)["path"], "renamed.txt");
    assert_eq!(std::fs::read_to_string(home.join("renamed.txt")).unwrap(), "keep");
    assert_eq!(by_id(6)["errorCode"], "files_name_taken");
    assert_eq!(std::fs::read_to_string(home.join("taken.txt")).unwrap(), "taken");
    #[cfg(unix)]
    {
        assert_eq!(by_id(7)["errorCode"], "files_rename_refused");
        assert!(home.join("link.txt").symlink_metadata().unwrap().file_type().is_symlink());
        assert!(!home.join("moved.txt").exists());
    }
    assert_eq!(by_id(8)["errorCode"], "files_name_invalid");
    assert_eq!(by_id(9)["errorCode"], "outside_workspace");
    assert_eq!(std::fs::read_to_string(outside.join("secret.txt")).unwrap(), "secret");
    assert_eq!(by_id(10)["path"], "folder2");
    assert!(home.join("folder2/new.txt").exists());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn test_files_write_hash_conflict_and_refusals() {
    let base = std::env::temp_dir().join(format!("oopbot_files_write_{}", epoch_ms()));
    let home = base.join("home");
    let outside = base.join("outside");
    std::fs::create_dir_all(home.join("sub")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(home.join("note.txt"), "before").unwrap();
    std::fs::write(home.join("bin.dat"), [0xff, 0x00, 0xfe]).unwrap();
    std::fs::write(outside.join("secret.txt"), "secret").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(home.join("note.txt"), home.join("link.txt")).unwrap();
    let home_str = home.to_string_lossy();
    let before_hash = sha256_hex(b"before");
    let reqs = format!(
        "{{\"type\":\"oopbot_files_read\",\"id\":1,\"rootKind\":\"home\",\"path\":\"note.txt\"}}\n\
         {{\"type\":\"oopbot_files_write\",\"id\":2,\"rootKind\":\"home\",\"path\":\"note.txt\",\"content\":\"after\",\"baseHash\":\"{}\"}}\n\
         {{\"type\":\"oopbot_files_write\",\"id\":3,\"rootKind\":\"home\",\"path\":\"note.txt\",\"content\":\"stale\",\"baseHash\":\"{}\"}}\n\
         {{\"type\":\"oopbot_files_write\",\"id\":4,\"rootKind\":\"home\",\"path\":\"note.txt\",\"content\":\"forced\",\"baseHash\":\"{}\",\"force\":true}}\n\
         {{\"type\":\"oopbot_files_write\",\"id\":5,\"rootKind\":\"home\",\"path\":\"../outside/secret.txt\",\"content\":\"pwned\",\"force\":true}}\n\
         {{\"type\":\"oopbot_files_write\",\"id\":6,\"rootKind\":\"home\",\"path\":\"sub\",\"content\":\"x\",\"force\":true}}\n\
         {{\"type\":\"oopbot_files_write\",\"id\":7,\"rootKind\":\"home\",\"path\":\"bin.dat\",\"content\":\"x\",\"force\":true}}\n\
         {{\"type\":\"oopbot_files_write\",\"id\":8,\"rootKind\":\"home\",\"path\":\"link.txt\",\"content\":\"x\",\"force\":true}}\n",
        before_hash, before_hash, before_hash
    );
    let mut out = Vec::new();
    run_files_loop(&home_str, Cursor::new(reqs.into_bytes()), &mut out).unwrap();
    let lines: Vec<Value> = String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .collect();
    let by_id = |id: i64| lines.iter().find(|v| v["id"] == id).unwrap().clone();
    // Read carries the hash the write must bring back.
    assert_eq!(by_id(1)["hash"], before_hash);
    // Matching hash writes in home and answers the new hash.
    assert_eq!(by_id(2)["hash"], sha256_hex(b"after"));
    // The same base hash again is stale: refused, file untouched by it.
    assert_eq!(by_id(3)["errorCode"], "files_conflict");
    // Force (the user chose overwrite in the conflict dialog) wins.
    assert_eq!(by_id(4)["hash"], sha256_hex(b"forced"));
    assert_eq!(std::fs::read_to_string(home.join("note.txt")).unwrap(), "forced");
    // Traversal, directory, binary, and symlink writes are refused.
    assert_eq!(by_id(5)["errorCode"], "outside_workspace");
    assert_eq!(std::fs::read_to_string(outside.join("secret.txt")).unwrap(), "secret");
    assert_eq!(by_id(6)["errorCode"], "files_write_refused");
    assert_eq!(by_id(7)["errorCode"], "files_write_refused");
    assert_eq!(std::fs::read(home.join("bin.dat")).unwrap(), vec![0xff, 0x00, 0xfe]);
    #[cfg(unix)]
    assert_eq!(by_id(8)["errorCode"], "files_write_refused");
    // No temp file is left behind in the folder.
    assert!(std::fs::read_dir(&home).unwrap().flatten().all(|e| {
        !e.file_name().to_string_lossy().starts_with(".oopbot-write-")
    }));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn test_rename_noreplace_refuses_existing_target() {
    let base = std::env::temp_dir().join(format!("oopbot_rename_noreplace_{}", epoch_ms()));
    std::fs::create_dir_all(&base).unwrap();
    let from = base.join("from.txt");
    let to = base.join("to.txt");
    std::fs::write(&from, "keep").unwrap();
    std::fs::write(&to, "taken").unwrap();
    // The atomic path itself refuses: neither file is touched.
    let err = rename_noreplace(&from, &to).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read_to_string(&from).unwrap(), "keep");
    assert_eq!(std::fs::read_to_string(&to).unwrap(), "taken");
    let free = base.join("free.txt");
    rename_noreplace(&from, &free).unwrap();
    assert_eq!(std::fs::read_to_string(&free).unwrap(), "keep");
    assert!(!from.exists());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn test_sha256_hex() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"hello world"),
        "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9"
    );
}

#[test]
fn test_files_trash_restore_purge_and_transfer() {
    let base = std::env::temp_dir().join(format!("oopbot_files_trash_{}", epoch_ms()));
    let home = base.join("home");
    let ws = home.join("repo");
    let outside = base.join("outside");
    std::fs::create_dir_all(ws.join("src/nested")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(ws.join("a.txt"), "a").unwrap();
    std::fs::write(ws.join("src/b.txt"), "b").unwrap();
    std::fs::write(outside.join("secret.txt"), "secret").unwrap();
    // A folder holding a symlink out of the root, and a link entry itself.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.join("secret.txt"), ws.join("src/escape")).unwrap();
        std::os::unix::fs::symlink(outside.join("secret.txt"), ws.join("link.txt")).unwrap();
    }
    let home_str = home.to_string_lossy().to_string();
    let ws_str = ws.to_string_lossy().to_string();
    let run = |reqs: String| -> Vec<Value> {
        let mut out = Vec::new();
        run_files_loop(&home_str, Cursor::new(reqs.into_bytes()), &mut out).unwrap();
        String::from_utf8_lossy(&out)
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .collect()
    };
    let by_id = |lines: &[Value], id: i64| {
        lines.iter().find(|v| v["id"] == id).unwrap().clone()
    };

    // Batch trash: one traversal fails per-entry, the rest succeed; the
    // symlink entry and the folder with an escaping link move as links.
    let lines = run(format!(
        "{{\"type\":\"oopbot_files_trash\",\"id\":1,\"root\":\"{ws_str}\",\"paths\":[\"a.txt\",\"../outside/secret.txt\",\"src\",\"link.txt\",\"missing.txt\"]}}\n"
    ));
    let results = by_id(&lines, 1)["results"].as_array().unwrap().clone();
    assert_eq!(results[0]["ok"], true);
    assert_eq!(results[1]["ok"], false);
    assert_eq!(results[1]["errorCode"], "outside_workspace");
    assert_eq!(results[2]["ok"], true);
    #[cfg(unix)]
    assert_eq!(results[3]["ok"], true);
    assert_eq!(results[4]["ok"], false);
    assert!(!ws.join("a.txt").exists());
    assert!(!ws.join("src").exists());
    // The link's target is untouched, and the workspace itself holds no
    // trash: it lives under home, outside the repo (git status stays clean).
    assert_eq!(std::fs::read_to_string(outside.join("secret.txt")).unwrap(), "secret");
    assert!(!ws.join(".oopbot-trash").exists());
    assert!(home.join(".oopbot-trash/workspaces").is_dir());

    // Trash list shows origins; restore brings a.txt and src back.
    let lines = run(format!(
        "{{\"type\":\"oopbot_files_trash_list\",\"id\":2,\"root\":\"{ws_str}\"}}\n"
    ));
    let entries = by_id(&lines, 2)["entries"].as_array().unwrap().clone();
    assert!(entries.iter().any(|e| e["originalPath"] == "a.txt"));
    let id_of = |origin: &str| {
        entries
            .iter()
            .find(|e| e["originalPath"] == origin)
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let lines = run(format!(
        "{{\"type\":\"oopbot_files_restore\",\"id\":3,\"root\":\"{ws_str}\",\"ids\":[\"{}\",\"{}\"]}}\n",
        id_of("a.txt"),
        id_of("src")
    ));
    let results = by_id(&lines, 3)["results"].as_array().unwrap().clone();
    assert_eq!(results[0]["ok"], true);
    assert_eq!(results[1]["ok"], true);
    assert_eq!(std::fs::read_to_string(ws.join("a.txt")).unwrap(), "a");
    assert_eq!(std::fs::read_to_string(ws.join("src/b.txt")).unwrap(), "b");
    #[cfg(unix)]
    assert!(ws.join("src/escape").symlink_metadata().unwrap().file_type().is_symlink());

    // Restore conflict: trash a.txt, recreate it, restore refuses.
    let lines = run(format!(
        "{{\"type\":\"oopbot_files_trash\",\"id\":4,\"root\":\"{ws_str}\",\"paths\":[\"a.txt\"]}}\n"
    ));
    let trashed_id = by_id(&lines, 4)["results"][0]["trashId"].as_str().unwrap().to_string();
    std::fs::write(ws.join("a.txt"), "new").unwrap();
    let lines = run(format!(
        "{{\"type\":\"oopbot_files_restore\",\"id\":5,\"root\":\"{ws_str}\",\"ids\":[\"{trashed_id}\"]}}\n"
    ));
    assert_eq!(by_id(&lines, 5)["results"][0]["ok"], false);
    assert_eq!(by_id(&lines, 5)["results"][0]["errorCode"], "files_name_taken");
    assert_eq!(std::fs::read_to_string(ws.join("a.txt")).unwrap(), "new");

    // Move into own descendant and copy overwrite refuse; move/copy work.
    std::fs::create_dir_all(ws.join("dest")).unwrap();
    std::fs::write(ws.join("dest/b.txt"), "taken").unwrap();
    let lines = run(format!(
        "{{\"type\":\"oopbot_files_move\",\"id\":6,\"root\":\"{ws_str}\",\"paths\":[\"src\"],\"dest\":\"src/nested\"}}\n\
         {{\"type\":\"oopbot_files_copy\",\"id\":7,\"root\":\"{ws_str}\",\"paths\":[\"src/b.txt\"],\"dest\":\"dest\"}}\n\
         {{\"type\":\"oopbot_files_copy\",\"id\":8,\"root\":\"{ws_str}\",\"paths\":[\"a.txt\"],\"dest\":\"dest\"}}\n\
         {{\"type\":\"oopbot_files_move\",\"id\":9,\"root\":\"{ws_str}\",\"paths\":[\"dest/a.txt\"],\"dest\":\"../outside\"}}\n"
    ));
    assert_eq!(by_id(&lines, 6)["results"][0]["errorCode"], "files_into_itself");
    assert_eq!(by_id(&lines, 7)["results"][0]["errorCode"], "files_name_taken");
    assert_eq!(std::fs::read_to_string(ws.join("dest/b.txt")).unwrap(), "taken");
    assert_eq!(by_id(&lines, 8)["results"][0]["ok"], true);
    assert_eq!(by_id(&lines, 9)["results"][0]["ok"], false);
    assert!(!outside.join("a.txt").exists());

    // Move onto itself is a no-op success (cut, then paste back at the
    // top); copy onto itself still refuses as a name collision.
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.join("secret.txt"), ws.join("self-link.txt")).unwrap();
    let lines = run(format!(
        "{{\"type\":\"oopbot_files_move\",\"id\":20,\"root\":\"{ws_str}\",\"paths\":[\"a.txt\"],\"dest\":\".\"}}\n\
         {{\"type\":\"oopbot_files_move\",\"id\":21,\"root\":\"{ws_str}\",\"paths\":[\"src\"],\"dest\":\".\"}}\n\
         {{\"type\":\"oopbot_files_copy\",\"id\":22,\"root\":\"{ws_str}\",\"paths\":[\"a.txt\"],\"dest\":\".\"}}\n\
         {{\"type\":\"oopbot_files_move\",\"id\":23,\"root\":\"{ws_str}\",\"paths\":[\"self-link.txt\"],\"dest\":\".\"}}\n"
    ));
    assert_eq!(by_id(&lines, 20)["results"][0]["ok"], true);
    assert_eq!(by_id(&lines, 21)["results"][0]["ok"], true);
    assert_eq!(std::fs::read_to_string(ws.join("a.txt")).unwrap(), "new");
    assert_eq!(std::fs::read_to_string(ws.join("src/b.txt")).unwrap(), "b");
    assert_eq!(by_id(&lines, 22)["results"][0]["errorCode"], "files_name_taken");
    #[cfg(unix)]
    {
        assert_eq!(by_id(&lines, 23)["results"][0]["ok"], true);
        assert!(ws.join("self-link.txt").symlink_metadata().unwrap().file_type().is_symlink());
    }

    // Purge all permanently empties this workspace's trash only.
    let lines = run(format!(
        "{{\"type\":\"oopbot_files_purge\",\"id\":10,\"root\":\"{ws_str}\",\"all\":true}}\n\
         {{\"type\":\"oopbot_files_trash_list\",\"id\":11,\"root\":\"{ws_str}\"}}\n"
    ));
    assert!(by_id(&lines, 10)["results"].as_array().unwrap().iter().all(|r| r["ok"] == true));
    assert_eq!(by_id(&lines, 11)["entries"].as_array().unwrap().len(), 0);
    assert_eq!(std::fs::read_to_string(outside.join("secret.txt")).unwrap(), "secret");

    // Home root: trash is home's own .oopbot-trash, and trashing it refuses.
    std::fs::write(home.join("junk.txt"), "junk").unwrap();
    let lines = run(
        "{\"type\":\"oopbot_files_trash\",\"id\":12,\"rootKind\":\"home\",\"paths\":[\"junk.txt\"]}\n\
         {\"type\":\"oopbot_files_trash\",\"id\":13,\"rootKind\":\"home\",\"paths\":[\".oopbot-trash\"]}\n"
            .to_string(),
    );
    assert_eq!(by_id(&lines, 12)["results"][0]["ok"], true);
    assert!(!home.join("junk.txt").exists());
    assert_eq!(by_id(&lines, 13)["results"][0]["errorCode"], "files_trash_refused");
    let _ = std::fs::remove_dir_all(&base);
}

/// Post-merge audit #115 falsifiers: canonical into-itself (M1), restore
/// parent symlink out (M2), workspace = home trash guard (M3), FIFO
/// copy refusing instead of hanging (M4).
#[test]
#[cfg(unix)]
fn test_files_audit_m1_m4_refusals() {
    let base = std::env::temp_dir().join(format!("oopbot_files_audit_{}", epoch_ms()));
    let home = base.join("home");
    let ws = home.join("repo");
    let outside = base.join("outside");
    std::fs::create_dir_all(ws.join("a/b")).unwrap();
    std::fs::create_dir_all(ws.join("dest")).unwrap();
    std::fs::create_dir_all(ws.join("d/g")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(ws.join("a/b/f.txt"), "f").unwrap();
    std::fs::write(ws.join("d/g/f.txt"), "g").unwrap();
    std::os::unix::fs::symlink(ws.join("a"), ws.join("alias")).unwrap();
    let home_str = home.to_string_lossy().to_string();
    let ws_str = ws.to_string_lossy().to_string();
    let run = |reqs: String| -> Vec<Value> {
        let mut out = Vec::new();
        run_files_loop(&home_str, Cursor::new(reqs.into_bytes()), &mut out).unwrap();
        String::from_utf8_lossy(&out)
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .collect()
    };
    let by_id = |lines: &[Value], id: i64| lines.iter().find(|v| v["id"] == id).unwrap().clone();

    // M1: copy into own descendant via ./ spelling and via alias symlink.
    let lines = run(format!(
        "{{\"type\":\"oopbot_files_copy\",\"id\":1,\"root\":\"{ws_str}\",\"paths\":[\"a\"],\"dest\":\"./a/b\"}}\n\
         {{\"type\":\"oopbot_files_copy\",\"id\":2,\"root\":\"{ws_str}\",\"paths\":[\"a\"],\"dest\":\"alias/b\"}}\n\
         {{\"type\":\"oopbot_files_move\",\"id\":3,\"root\":\"{ws_str}\",\"paths\":[\"a\"],\"dest\":\"./a/b\"}}\n"
    ));
    for id in [1, 2, 3] {
        assert_eq!(by_id(&lines, id)["results"][0]["errorCode"], "files_into_itself", "id {id}");
    }
    assert!(!ws.join("a/b/a").exists());

    // M4: a folder holding a FIFO fails fast per-entry, partial removed.
    std::fs::create_dir_all(ws.join("pipes")).unwrap();
    std::fs::write(ws.join("pipes/ok.txt"), "ok").unwrap();
    let mkfifo = std::process::Command::new("mkfifo")
        .arg(ws.join("pipes/pipe"))
        .status()
        .unwrap();
    assert!(mkfifo.success());
    let lines = run(format!(
        "{{\"type\":\"oopbot_files_copy\",\"id\":4,\"root\":\"{ws_str}\",\"paths\":[\"pipes\"],\"dest\":\"dest\"}}\n"
    ));
    assert_eq!(by_id(&lines, 4)["results"][0]["errorCode"], "files_special_refused");
    assert!(!ws.join("dest/pipes").exists());

    // M2: restore whose origin parent became a symlink out creates
    // nothing outside the root.
    let lines = run(format!(
        "{{\"type\":\"oopbot_files_trash\",\"id\":5,\"root\":\"{ws_str}\",\"paths\":[\"d/g/f.txt\"]}}\n"
    ));
    let trashed = by_id(&lines, 5)["results"][0]["trashId"].as_str().unwrap().to_string();
    std::fs::remove_dir_all(ws.join("d")).unwrap();
    std::os::unix::fs::symlink(&outside, ws.join("d")).unwrap();
    let lines = run(format!(
        "{{\"type\":\"oopbot_files_restore\",\"id\":6,\"root\":\"{ws_str}\",\"ids\":[\"{trashed}\"]}}\n"
    ));
    assert_eq!(by_id(&lines, 6)["results"][0]["ok"], false);
    assert!(!outside.join("g").exists());

    // M3: workspace = home — the trash inside the root is guarded for
    // the workspace kind too, by canonical location.
    std::fs::write(home.join("junk.txt"), "junk").unwrap();
    let lines = run(format!(
        "{{\"type\":\"oopbot_files_trash\",\"id\":7,\"root\":\"{home_str}\",\"paths\":[\"junk.txt\"]}}\n"
    ));
    assert_eq!(by_id(&lines, 7)["results"][0]["ok"], true);
    let workspaces = home.join(".oopbot-trash/workspaces");
    let hash_dir = std::fs::read_dir(&workspaces).unwrap().next().unwrap().unwrap().path();
    let hash = hash_dir.file_name().unwrap().to_string_lossy().to_string();
    let entry = std::fs::read_dir(hash_dir.join("files")).unwrap().next().unwrap().unwrap();
    let entry_rel = format!(
        ".oopbot-trash/workspaces/{hash}/files/{}",
        entry.file_name().to_string_lossy()
    );
    let lines = run(format!(
        "{{\"type\":\"oopbot_files_trash\",\"id\":8,\"root\":\"{home_str}\",\"paths\":[\"{entry_rel}\"]}}\n\
         {{\"type\":\"oopbot_files_copy\",\"id\":9,\"root\":\"{home_str}\",\"paths\":[\"{entry_rel}\"],\"dest\":\".\"}}\n\
         {{\"type\":\"oopbot_files_copy\",\"id\":10,\"root\":\"{home_str}\",\"paths\":[\"repo/a/b/f.txt\"],\"dest\":\".oopbot-trash/workspaces/{hash}/files\"}}\n"
    ));
    for id in [8, 9, 10] {
        assert_eq!(by_id(&lines, id)["results"][0]["errorCode"], "files_trash_refused", "id {id}");
    }
    assert!(entry.path().exists());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn test_files_chunk_roundtrip_and_refusals() {
    let base = std::env::temp_dir().join(format!("oopbot_files_chunk_{}", epoch_ms()));
    let home = base.join("home");
    let outside = base.join("outside");
    std::fs::create_dir_all(home.join("sub")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    // Bigger than one chunk, patterned so a swapped chunk changes the hash.
    let payload: Vec<u8> = (0..(600 * 1024)).map(|i| (i % 251) as u8).collect();
    std::fs::write(home.join("big.bin"), &payload).unwrap();
    std::fs::write(home.join("taken.txt"), "taken").unwrap();
    std::fs::write(outside.join("secret.txt"), "secret").unwrap();
    let home_str = home.to_string_lossy();
    let b64 = |bytes: &[u8]| super::super::browse_files::encode_base64(bytes);
    let reqs = format!(
        "{{\"type\":\"oopbot_files_read_chunk\",\"id\":1,\"rootKind\":\"home\",\"path\":\"big.bin\",\"offset\":0,\"limit\":524288}}\n\
         {{\"type\":\"oopbot_files_read_chunk\",\"id\":2,\"rootKind\":\"home\",\"path\":\"big.bin\",\"offset\":524288,\"limit\":524288}}\n\
         {{\"type\":\"oopbot_files_read_chunk\",\"id\":3,\"rootKind\":\"home\",\"path\":\"../outside/secret.txt\",\"offset\":0}}\n\
         {{\"type\":\"oopbot_files_read_chunk\",\"id\":4,\"rootKind\":\"home\",\"path\":\"sub\",\"offset\":0}}\n\
         {{\"type\":\"oopbot_files_upload_chunk\",\"id\":5,\"rootKind\":\"home\",\"path\":\"sub\",\"name\":\"up.bin\",\"uploadId\":\"u1\",\"offset\":0,\"content\":\"{}\"}}\n\
         {{\"type\":\"oopbot_files_upload_chunk\",\"id\":6,\"rootKind\":\"home\",\"path\":\"sub\",\"name\":\"up.bin\",\"uploadId\":\"u1\",\"offset\":524288,\"content\":\"{}\",\"final\":true}}\n\
         {{\"type\":\"oopbot_files_upload_chunk\",\"id\":7,\"rootKind\":\"home\",\"path\":\".\",\"name\":\"taken.txt\",\"uploadId\":\"u2\",\"offset\":0,\"content\":\"{}\",\"final\":true}}\n\
         {{\"type\":\"oopbot_files_upload_chunk\",\"id\":8,\"rootKind\":\"home\",\"path\":\"../outside\",\"name\":\"bad.bin\",\"uploadId\":\"u3\",\"offset\":0,\"content\":\"{}\",\"final\":true}}\n\
         {{\"type\":\"oopbot_files_upload_chunk\",\"id\":9,\"rootKind\":\"home\",\"path\":\".\",\"name\":\"huge.bin\",\"uploadId\":\"u4\",\"offset\":{},\"content\":\"{}\",\"final\":true}}\n\
         {{\"type\":\"oopbot_files_upload_chunk\",\"id\":10,\"rootKind\":\"home\",\"path\":\".\",\"name\":\"gap.bin\",\"uploadId\":\"u5\",\"offset\":10,\"content\":\"{}\",\"final\":true}}\n\
         {{\"type\":\"oopbot_files_list\",\"id\":11,\"rootKind\":\"shared\",\"root\":\"{}\",\"path\":\".\"}}\n\
         {{\"type\":\"oopbot_files_upload_chunk\",\"id\":12,\"rootKind\":\"home\",\"path\":\".\",\"name\":\"empty.bin\",\"uploadId\":\"u6\",\"offset\":0,\"content\":\"\",\"final\":true}}\n\
         {{\"type\":\"oopbot_files_upload_chunk\",\"id\":13,\"rootKind\":\"home\",\"path\":\".\",\"name\":\"loop.bin\",\"uploadId\":\"u7\",\"offset\":0,\"content\":\"\"}}\n\
         {{\"type\":\"oopbot_files_upload_chunk\",\"id\":14,\"rootKind\":\"home\",\"path\":\".\",\"name\":\"never.bin\",\"uploadId\":\"u8\",\"offset\":0,\"content\":\"\",\"abort\":true}}\n\
         {{\"type\":\"oopbot_files_upload_chunk\",\"id\":15,\"rootKind\":\"home\",\"path\":\".\",\"name\":\"never.bin\",\"uploadId\":\"u8\",\"offset\":0,\"content\":\"\",\"abort\":true}}\n",
        b64(&payload[..524288]),
        b64(&payload[524288..]),
        b64(b"x"),
        b64(b"x"),
        32 * 1024 * 1024,
        b64(b"x"),
        b64(b"x"),
        outside.to_string_lossy(),
    );
    let mut out = Vec::new();
    run_files_loop(&home_str, Cursor::new(reqs.into_bytes()), &mut out).unwrap();
    let lines: Vec<Value> = String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .collect();
    let by_id = |id: i64| lines.iter().find(|v| v["id"] == id).unwrap().clone();
    // Download roundtrip: the two chunks reassemble to the file, hash intact.
    let mut downloaded = super::super::browse_files::decode_base64(by_id(1)["content"].as_str().unwrap()).unwrap();
    assert_eq!(by_id(1)["eof"], false);
    assert_eq!(by_id(1)["size"], payload.len() as u64);
    downloaded.extend(super::super::browse_files::decode_base64(by_id(2)["content"].as_str().unwrap()).unwrap());
    assert_eq!(by_id(2)["eof"], true);
    assert_eq!(super::super::git::sha256_hex(&downloaded), super::super::git::sha256_hex(&payload));
    assert_eq!(by_id(3)["errorCode"], "outside_workspace");
    assert_eq!(by_id(4)["errorCode"], "files_not_regular");
    // Upload roundtrip lands whole, no temp left behind.
    assert_eq!(by_id(5)["received"], 524288);
    assert_eq!(by_id(6)["done"], true);
    assert_eq!(by_id(6)["path"], "sub/up.bin");
    assert_eq!(
        super::super::git::sha256_hex(&std::fs::read(home.join("sub/up.bin")).unwrap()),
        super::super::git::sha256_hex(&payload)
    );
    assert!(!home.join("sub/.oopbot-upload-u1.tmp").exists());
    assert_eq!(by_id(7)["errorCode"], "files_name_taken");
    assert_eq!(std::fs::read_to_string(home.join("taken.txt")).unwrap(), "taken");
    assert_eq!(by_id(8)["errorCode"], "outside_workspace");
    assert!(!outside.join("bad.bin").exists());
    assert_eq!(by_id(9)["errorCode"], "files_upload_too_large");
    assert!(!home.join("huge.bin").exists());
    assert_eq!(by_id(10)["errorCode"], "files_upload_refused");
    assert!(!home.join("gap.bin").exists());
    // Shared takes no client path, exactly like home.
    assert_eq!(by_id(11)["errorCode"], "outside_workspace");
    assert_eq!(by_id(12)["done"], true);
    assert_eq!(std::fs::read(home.join("empty.bin")).unwrap().len(), 0);
    // An empty non-final chunk is refused, not acked: acking it looped a
    // client answering EOF with empty reads at 100% forever (v0.5.34).
    assert_eq!(by_id(13)["errorCode"], "files_upload_refused");
    assert!(!home.join("loop.bin").exists());
    assert!(!home.join(".oopbot-upload-u7.tmp").exists());
    // Abort is idempotent, temp or no temp: a client refusing an oversize
    // first chunk itself still aborts an upload the engine never created,
    // and a repeated abort is the same success, never an error.
    assert_eq!(by_id(14)["aborted"], true);
    assert_eq!(by_id(15)["aborted"], true);
    assert!(!home.join("never.bin").exists());
    assert!(!home.join(".oopbot-upload-u8.tmp").exists());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn test_files_search_name_content_caps_and_refusals() {
    let base = std::env::temp_dir().join(format!("oopbot_files_search_{}", epoch_ms()));
    let home = base.join("home");
    let outside = base.join("outside");
    std::fs::create_dir_all(home.join("sub/deep")).unwrap();
    std::fs::create_dir_all(home.join(".oopbot-trash/home")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(home.join("Catatan.txt"), "baris satu\nKucing Oren tidur\n").unwrap();
    std::fs::write(home.join("sub/deep/kucing.md"), "# kucing\n").unwrap();
    std::fs::write(home.join("sub/binary.bin"), b"\x00\x01kucing\x00").unwrap();
    std::fs::write(
        home.join(".oopbot-trash/home/kucing-trashed.txt"),
        "kucing\n",
    )
    .unwrap();
    std::fs::write(outside.join("kucing-secret.txt"), "kucing\n").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            outside.join("kucing-secret.txt"),
            home.join("kucing-link.txt"),
        )
        .unwrap();
        std::os::unix::fs::symlink(&outside, home.join("outside-link")).unwrap();
    }
    let home_str = home.to_string_lossy();
    let reqs = concat!(
        "{\"type\":\"oopbot_files_search\",\"id\":1,\"rootKind\":\"home\",\"query\":\"KUCING\",\"mode\":\"name\"}\n",
        "{\"type\":\"oopbot_files_search\",\"id\":2,\"rootKind\":\"home\",\"query\":\"kucing oren\",\"mode\":\"content\"}\n",
        "{\"type\":\"oopbot_files_search\",\"id\":3,\"rootKind\":\"home\",\"query\":\"kucing\",\"mode\":\"content\"}\n",
        "{\"type\":\"oopbot_files_search\",\"id\":4,\"rootKind\":\"home\",\"root\":\"/etc\",\"query\":\"kucing\"}\n",
        "{\"type\":\"oopbot_files_search\",\"id\":5,\"rootKind\":\"home\",\"query\":\"kucing\",\"mode\":\"regex\"}\n",
    );
    let mut out = Vec::new();
    run_files_loop(&home_str, Cursor::new(reqs.as_bytes().to_vec()), &mut out).unwrap();
    let lines: Vec<Value> = String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .collect();
    let by_id = |id: i64| lines.iter().find(|v| v["id"] == id).unwrap().clone();
    let paths = |id: i64| -> Vec<String> {
        by_id(id)["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["path"].as_str().unwrap().to_string())
            .collect()
    };
    // Name: case-insensitive, nested found; trash and the link out of the
    // root never appear, and the linked folder is not descended into.
    assert_eq!(paths(1), vec!["sub/deep/kucing.md".to_string()]);
    assert_eq!(by_id(1)["truncated"], false);
    // Content: snippet + line from the text file only.
    assert_eq!(paths(2), vec!["Catatan.txt".to_string()]);
    assert_eq!(by_id(2)["results"][0]["line"], 2);
    assert_eq!(by_id(2)["results"][0]["snippet"], "Kucing Oren tidur");
    // Content skips binary and links: only the two real text files match.
    assert_eq!(
        paths(3),
        vec!["Catatan.txt".to_string(), "sub/deep/kucing.md".to_string()]
    );
    assert_eq!(by_id(4)["errorCode"], "outside_workspace");
    assert_eq!(by_id(5)["errorCode"], "files_search_refused");
    // Caps: result cap and visit budget both stop the walk, truncated.
    for i in 0..10 {
        std::fs::write(home.join(format!("cap-{i}.txt")), "cap\n").unwrap();
    }
    let req = serde_json::json!({"query": "cap-", "mode": "name"});
    let capped = super::super::files_ops::search_with_limits(
        &req,
        &home_str,
        super::super::files_ops::SearchLimits {
            results: 3,
            visits: 20_000,
            budget: std::time::Duration::from_secs(5),
        },
    )
    .unwrap();
    assert_eq!(capped["results"].as_array().unwrap().len(), 3);
    assert_eq!(capped["truncated"], true);
    let starved = super::super::files_ops::search_with_limits(
        &req,
        &home_str,
        super::super::files_ops::SearchLimits {
            results: 200,
            visits: 2,
            budget: std::time::Duration::ZERO,
        },
    )
    .unwrap();
    assert_eq!(starved["truncated"], true);
    // M3: the visit cap binds while iterating one flat folder — with a
    // budget of 5 visits over 10 matching files, at most 5 are ever kept
    // or returned, and the walk reports truncated instead of collecting
    // and sorting the whole folder first.
    let flat = super::super::files_ops::search_with_limits(
        &req,
        &home_str,
        super::super::files_ops::SearchLimits {
            results: 200,
            visits: 5,
            budget: std::time::Duration::from_secs(5),
        },
    )
    .unwrap();
    assert!(flat["results"].as_array().unwrap().len() <= 5);
    assert_eq!(flat["truncated"], true);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn test_files_machine_entries_hidden_and_refused() {
    let base = std::env::temp_dir().join(format!("oopbot_files_machine_{}", epoch_ms()));
    let home = base.join("home");
    let root = home.join(".oopbot");
    std::fs::create_dir_all(root.join("sessions")).unwrap();
    std::fs::create_dir_all(root.join("workspace")).unwrap();
    std::fs::create_dir_all(root.join("system/extensions/ext")).unwrap();
    std::fs::create_dir_all(root.join("system/bin")).unwrap();
    std::fs::create_dir_all(root.join("data/results/scope")).unwrap();
    std::fs::write(root.join("auth.json"), "{\"secret\":1}").unwrap();
    std::fs::write(root.join("settings.json"), "{}").unwrap();
    std::fs::write(root.join("sessions/chat.jsonl"), "transcript").unwrap();
    std::fs::write(root.join("system/auth.json"), "{\"secret\":2}").unwrap();
    std::fs::write(root.join("system/extensions/ext/index.js"), "export {};").unwrap();
    std::fs::write(root.join("data/results/scope/r.json"), "receipt-blob").unwrap();
    std::fs::write(root.join("MEMORY.md"), "index").unwrap();
    let home_str = home.to_string_lossy();
    let reqs = concat!(
        "{\"type\":\"oopbot_files_list\",\"id\":1,\"rootKind\":\"oopbot\",\"path\":\".\"}\n",
        "{\"type\":\"oopbot_files_read\",\"id\":2,\"rootKind\":\"oopbot\",\"path\":\"auth.json\"}\n",
        "{\"type\":\"oopbot_files_read\",\"id\":3,\"rootKind\":\"home\",\"path\":\".oopbot/settings.json\"}\n",
        "{\"type\":\"oopbot_files_list\",\"id\":4,\"rootKind\":\"oopbot\",\"path\":\"sessions\"}\n",
        "{\"type\":\"oopbot_files_trash\",\"id\":5,\"rootKind\":\"oopbot\",\"paths\":[\"auth.json\"]}\n",
        "{\"type\":\"oopbot_files_create\",\"id\":6,\"rootKind\":\"oopbot\",\"path\":\".\",\"name\":\"models.json\"}\n",
        "{\"type\":\"oopbot_files_search\",\"id\":7,\"rootKind\":\"oopbot\",\"query\":\"secret\",\"mode\":\"content\"}\n",
        "{\"type\":\"oopbot_files_read\",\"id\":8,\"rootKind\":\"oopbot\",\"path\":\"MEMORY.md\"}\n",
        "{\"type\":\"oopbot_files_read\",\"id\":9,\"rootKind\":\"oopbot\",\"path\":\"system/auth.json\"}\n",
        "{\"type\":\"oopbot_files_list\",\"id\":10,\"rootKind\":\"oopbot\",\"path\":\"system\"}\n",
        "{\"type\":\"oopbot_files_create\",\"id\":11,\"rootKind\":\"oopbot\",\"path\":\"system/extensions/ext\",\"name\":\"evil.js\"}\n",
        "{\"type\":\"oopbot_files_read\",\"id\":12,\"rootKind\":\"oopbot\",\"path\":\"data/results/scope/r.json\"}\n",
        "{\"type\":\"oopbot_files_list\",\"id\":13,\"rootKind\":\"oopbot\",\"path\":\"data\"}\n",
    );
    let mut out = Vec::new();
    run_files_loop(&home_str, Cursor::new(reqs.as_bytes().to_vec()), &mut out).unwrap();
    let lines: Vec<Value> = String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .collect();
    let by_id = |id: i64| lines.iter().find(|v| v["id"] == id).unwrap().clone();
    let listing = by_id(1);
    let names: Vec<&str> = listing["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["name"].as_str())
        .collect();
    assert!(names.contains(&"MEMORY.md") && names.contains(&"workspace"));
    assert!(names.contains(&"data"), "data/ stays visible to the owner");
    assert!(!names.contains(&"auth.json") && !names.contains(&"sessions"));
    assert!(!names.contains(&"system"), "system/ never listed");
    for id in [2, 3, 4, 5, 6, 9, 10, 11] {
        assert_eq!(by_id(id)["errorCode"], "files_machine_protected", "id {id}");
    }
    assert!(by_id(7)["results"].as_array().unwrap().is_empty());
    assert_eq!(by_id(8)["content"], "index");
    // data/results: the owner reads it in the Explorer (only the
    // agent's direct access is closed, behind recall_get).
    assert_eq!(by_id(12)["content"], "receipt-blob");
    let data_listing = by_id(13);
    let data_names: Vec<&str> = data_listing["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["name"].as_str())
        .collect();
    assert!(data_names.contains(&"results"));
    assert!(root.join("auth.json").exists());
    let _ = std::fs::remove_dir_all(&base);
}
