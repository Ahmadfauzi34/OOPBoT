#[allow(unused_imports)]
use crate::config::{ModelCatalog, ModelInfo};
#[allow(unused_imports)]
use crate::common::fs::read_json_file;
#[allow(unused_imports)]
use crate::common::time::{epoch_ms, iso_now, parse_iso_to_epoch_ms_opt as parse_iso_to_epoch_ms};

use super::*;
use std::io::Cursor;

fn spawn_provider_models_mock(
    responses: Vec<(u16, String, String)>,
) -> (
    String,
    Arc<Mutex<Vec<String>>>,
    std::thread::JoinHandle<()>,
) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let base_url = format!("http://127.0.0.1:{}", port);
    let captured = Arc::new(Mutex::new(Vec::new()));
    let captured_clone = Arc::clone(&captured);
    let handle = std::thread::spawn(move || {
        for (status, content_type, body) in responses {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 8192];
            let n = std::io::Read::read(&mut stream, &mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            captured_clone.lock().unwrap().push(req);
            let reason = match status {
                200 => "OK",
                401 => "Unauthorized",
                404 => "Not Found",
                429 => "Too Many Requests",
                _ => "Error",
            };
            let reply = format!(
                "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                status,
                reason,
                content_type,
                body.len(),
                body
            );
            let _ = stream.write_all(reply.as_bytes());
            let _ = stream.flush();
        }
    });
    (base_url, captured, handle)
}

#[tokio::test]
async fn reg005_handle_provider_models_fails_closed_on_bad_url_and_http_errors() {
    // 1. Empty / non-HTTP URL -> bad_url (never returns builtin catalog)
    let empty = handle_provider_models(&json!({})).await;
    assert_eq!(empty["ok"], false);
    assert_eq!(empty["code"], "bad_url");

    let ftp = handle_provider_models(&json!({ "baseUrl": "ftp://example.com" })).await;
    assert_eq!(ftp["ok"], false);
    assert_eq!(ftp["code"], "bad_url");

    // 2. HTTP 401 -> unauthorized, 404 -> not_found, HTML/invalid JSON -> bad_response
    let (base_url, _req_log, server) = spawn_provider_models_mock(vec![
        (
            401,
            "application/json".to_string(),
            json!({ "error": { "message": "Invalid API key" } }).to_string(),
        ),
        (404, "text/plain".to_string(), "Not found".to_string()),
        (200, "text/html".to_string(), "<!doctype html><html>login</html>".to_string()),
    ]);

    let unauth = handle_provider_models(&json!({
        "baseUrl": base_url,
        "apiKey": "bad-key",
        "api": "openai-completions"
    }))
    .await;
    assert_eq!(unauth["ok"], false);
    assert_eq!(unauth["code"], "unauthorized");
    assert!(unauth["error"].as_str().unwrap().contains("Invalid API key"));

    let nf = handle_provider_models(&json!({
        "baseUrl": base_url,
        "apiKey": "k",
        "api": "openai-completions"
    }))
    .await;
    assert_eq!(nf["ok"], false);
    assert_eq!(nf["code"], "not_found");

    let html = handle_provider_models(&json!({
        "baseUrl": base_url,
        "apiKey": "k",
        "api": "openai-completions"
    }))
    .await;
    assert_eq!(html["ok"], false);
    assert_eq!(html["code"], "bad_response");
    assert_eq!(html["i18n"]["key"], "provider_web_page");

    server.join().unwrap();
}

#[tokio::test]
async fn reg005_handle_provider_models_sends_protocol_specific_headers() {
    let (base_url, captured, server) = spawn_provider_models_mock(vec![
        (
            200,
            "application/json".to_string(),
            json!({ "models": [{ "name": "models/gemini-2.5-flash", "displayName": "Gemini 2.5 Flash" }] })
                .to_string(),
        ),
        (
            200,
            "application/json".to_string(),
            json!({ "data": [{ "id": "claude-sonnet-4-5", "display_name": "Claude Sonnet 4.5" }] })
                .to_string(),
        ),
        (
            200,
            "application/json".to_string(),
            json!({ "data": [{ "id": "local-qwen" }] }).to_string(),
        ),
    ]);

    // Google uses x-goog-api-key and /models?pageSize=100 (NO Authorization: Bearer)
    let google_res = handle_provider_models(&json!({
        "baseUrl": base_url,
        "apiKey": "AIza-test",
        "api": "google-generative-ai"
    }))
    .await;
    assert_eq!(google_res["ok"], true);
    assert_eq!(google_res["data"]["models"][0]["id"], "gemini-2.5-flash");

    // Anthropic uses x-api-key + anthropic-version
    let ant_res = handle_provider_models(&json!({
        "baseUrl": base_url,
        "apiKey": "sk-ant-test",
        "api": "anthropic-messages"
    }))
    .await;
    assert_eq!(ant_res["ok"], true);
    assert_eq!(ant_res["data"]["models"][0]["id"], "claude-sonnet-4-5");

    // OpenAI-compatible uses Bearer token (falling back to no-api-key)
    let oai_res = handle_provider_models(&json!({
        "baseUrl": base_url,
        "apiKey": "",
        "api": "openai-completions"
    }))
    .await;
    assert_eq!(oai_res["ok"], true);
    assert_eq!(oai_res["data"]["models"][0]["id"], "local-qwen");

    server.join().unwrap();
    let reqs = captured.lock().unwrap();
    assert_eq!(reqs.len(), 3);

    let g_lower = reqs[0].to_ascii_lowercase();
    assert!(reqs[0].starts_with("GET /models?pageSize=100 "));
    assert!(g_lower.contains("x-goog-api-key: aiza-test"));
    assert!(!g_lower.contains("authorization: bearer"));

    let a_lower = reqs[1].to_ascii_lowercase();
    assert!(reqs[1].starts_with("GET /models "));
    assert!(a_lower.contains("x-api-key: sk-ant-test"));
    assert!(a_lower.contains("anthropic-version: 2023-06-01"));

    let o_lower = reqs[2].to_ascii_lowercase();
    assert!(reqs[2].starts_with("GET /models "));
    assert!(o_lower.contains("authorization: bearer no-api-key"));
}

#[test]
fn test_handle_model_defaults() {
    let params = json!({
        "ids": ["gemini-2.5-flash", "unknown-model"],
        "api": "openai-completions"
    });
    let res = handle_model_defaults(&params);
    assert_eq!(res["type"], "oopbot_result");
    assert_eq!(res["ok"], true);
    let models = res["data"]["models"].as_array().unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(models[0]["id"], "gemini-2.5-flash");
    assert_eq!(models[1]["id"], "unknown-model");
}

#[test]
fn test_auth_status_schema_and_builtin() {
    let temp_dir = std::env::temp_dir().join(format!("oopbot_test_{}", epoch_ms()));
    let _ = std::fs::create_dir_all(&temp_dir);

    // Buat auth.json tiruan
    let auth_path = temp_dir.join("auth.json");
    let _ = std::fs::write(&auth_path, r#"{"google": {"apiKey": "test-key"}}"#);

    let res = handle_auth_status(&temp_dir);
    assert_eq!(res["type"], "oopbot_result");
    assert_eq!(res["ok"], true);

    let data = &res["data"];
    let builtin = data["builtin"].as_array().unwrap();
    assert_eq!(builtin.len(), 6);

    // Google harus configured = true
    let google_provider = builtin.iter().find(|p| p["id"] == "google").unwrap();
    assert_eq!(google_provider["configured"], true);
    assert_eq!(google_provider["type"], "api_key");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_base64_decode() {
    let text = "Halo OOPBoT dari native Termux!";
    let encoded = "SGFsbyBPT1BCb1QgZGFyaSBuYXRpdmUgVGVybXV4IQ==";
    let decoded = decode_base64(encoded).unwrap();
    assert_eq!(String::from_utf8_lossy(&decoded), text);
}

#[test]
fn test_save_attachments() {
    let temp_dir = std::env::temp_dir().join(format!("oopbot_attach_{}", epoch_ms()));
    let _ = std::fs::create_dir_all(&temp_dir);

    let params = json!({
        "cwd": "/some/cwd",
        "files": [
            {
                "name": "test.txt",
                "data": "SGFsbw=="
            }
        ]
    });

    let res = handle_save_attachments(&params, &temp_dir);
    assert_eq!(res["type"], "oopbot_result");
    assert_eq!(res["ok"], true);
    let paths = res["data"]["paths"].as_array().unwrap();
    assert_eq!(paths.len(), 1);
    let saved_path = paths[0].as_str().unwrap();
    assert!(Path::new(saved_path).exists());
    assert_eq!(std::fs::read_to_string(saved_path).unwrap(), "Halo");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_list_sessions_format() {
    let temp_dir = std::env::temp_dir().join(format!("oopbot_sess_{}", epoch_ms()));
    let sessions_dir = temp_dir.join("sessions").join("subfolder");
    let _ = std::fs::create_dir_all(&sessions_dir);

    let session_file = sessions_dir.join("test-session.jsonl");
    let header = json!({
        "type": "session",
        "id": "sess_123",
        "cwd": temp_dir.to_string_lossy(),
        "name": "Test Chat",
        "timestamp": 1700000000000u64,
    });
    let msg = json!({
        "type": "message",
        "message": {
            "role": "user",
            "content": "Pertanyaan pertama user"
        }
    });
    let content = format!("{}\n{}\n", header, msg);
    std::fs::write(&session_file, content).unwrap();

    let res = handle_list_sessions(&temp_dir, "/home");
    assert_eq!(res["type"], "oopbot_result");
    assert_eq!(res["ok"], true);
    let sessions = res["data"]["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["id"], "sess_123");
    assert_eq!(sessions[0]["name"], "Test Chat");
    assert_eq!(sessions[0]["firstMessage"], "Pertanyaan pertama user");
    assert_eq!(sessions[0]["messageCount"], 1);
    assert_eq!(sessions[0]["cwdExists"], true);

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[derive(Clone)]
struct SharedBuf(Arc<Mutex<Vec<u8>>>);
impl Write for SharedBuf {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.lock().unwrap().flush()
    }
}

#[tokio::test]
async fn test_rpc_stream_processing() {
    let _sink_guard = crate::interfaces::rpc::output_sink_test_mutex().lock().await;
    let temp_dir = std::env::temp_dir().join(format!(
        "oopbot_host_rpc_test_{}_{}",
        std::process::id(),
        epoch_ms()
    ));
    let _ = std::fs::create_dir_all(&temp_dir);

    let raw = Arc::new(Mutex::new(Vec::new()));
    let output_buf = Arc::new(Mutex::new(Box::new(SharedBuf(raw.clone())) as Box<dyn Write + Send + Sync>));
    set_output_sink(Some(output_buf));

    let mut server = RpcServer::new_in_dir(temp_dir.clone(), None, None, vec![]).unwrap();
    let input = b"{\"type\":\"get_state\",\"id\":\"test_1\"}\n";
    let cursor = Cursor::new(input);

    let res = server.run_loop_with_input(cursor).await;
    assert!(res.is_ok());

    set_output_sink(None);
    let _ = std::fs::remove_dir_all(&temp_dir);

    let bytes = raw.lock().unwrap().clone();
    let written = String::from_utf8_lossy(&bytes);
    assert!(written.contains("test_1"));
    assert!(written.contains("\"success\":true"));
}

#[test]
fn test_encode_base64_and_roundtrip() {
    let original = "Hello World! OOPBoT Native FileHost 2026";
    let encoded = encode_base64(original.as_bytes());
    let decoded = decode_base64(&encoded).expect("decode failed");
    assert_eq!(String::from_utf8_lossy(&decoded), original);
}

#[test]
fn test_is_probably_text() {
    let text = b"This is plain text with \n and \t.";
    assert!(is_probably_text(text));

    let binary = [0u8, 1, 2, 255, 0, 15];
    assert!(!is_probably_text(&binary));
}

#[test]
fn test_resolve_browse_path() {
    let home = "/data/data/com.termux/files/home";
    assert_eq!(resolve_browse_path("~", home), PathBuf::from(home));
    assert_eq!(resolve_browse_path("~/projects", home), PathBuf::from(home).join("projects"));
    assert_eq!(resolve_browse_path("/sdcard/Download", home), PathBuf::from("/sdcard/Download"));
}

#[test]
fn test_search_folders_recursive() {
    let temp_dir = std::env::temp_dir().join(format!("oopbot_search_{}", epoch_ms()));
    let sub1 = temp_dir.join("my_awesome_project");
    let sub2 = temp_dir.join("other_folder").join("my_nested_project");
    let _ = std::fs::create_dir_all(&sub1);
    let _ = std::fs::create_dir_all(&sub2);

    let mut results = Vec::new();
    search_folders_recursive(&temp_dir, "project", 0, 4, 10, &mut results);
    assert_eq!(results.len(), 2);

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_run_browse_loop() {
    let temp_dir = std::env::temp_dir().join(format!("oopbot_browse_{}", epoch_ms()));
    let sub = temp_dir.join("workspace_folder");
    let _ = std::fs::create_dir_all(&sub);

    let input = format!(
        "{{\"type\":\"oopbot_list\",\"id\":1,\"path\":\"{}\"}}\n",
        temp_dir.to_string_lossy()
    );
    let cursor = Cursor::new(input.into_bytes());
    let mut output = Vec::new();

    let res = run_browse_loop(&temp_dir.to_string_lossy(), cursor, &mut output);
    assert!(res.is_ok());

    let out_str = String::from_utf8_lossy(&output);
    assert!(out_str.contains("oopbot_places"));
    assert!(out_str.contains("oopbot_listing"));
    assert!(out_str.contains("workspace_folder"));

    let _ = std::fs::remove_dir_all(&temp_dir);
}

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
fn test_parse_git_diff_comprehensive() {
    let diff_sample = "\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,4 @@
 pub mod host;
-pub mod old;
+pub mod new_one;
+pub mod new_two;
diff --git a/new_file.txt b/new_file.txt
new file mode 100644
index 0000000..3333333
--- /dev/null
+++ b/new_file.txt
@@ -0,0 +1,2 @@
+Line 1
+Line 2
diff --git a/deleted.txt b/deleted.txt
deleted file mode 100644
--- a/deleted.txt
+++ /dev/null
@@ -1,1 +0,0 @@
-Bye
diff --git a/image.png b/image.png
Binary files a/image.png and b/image.png differ
";
    let files = parse_git_diff(diff_sample);
    assert_eq!(files.len(), 4);

    // 1. src/lib.rs (modified)
    assert_eq!(files[0]["path"], "src/lib.rs");
    assert_eq!(files[0]["change"], "modified");
    assert_eq!(files[0]["kind"], "text");
    assert_eq!(files[0]["additions"], 2);
    assert_eq!(files[0]["deletions"], 1);
    let hunks = files[0]["hunks"].as_array().unwrap();
    assert_eq!(hunks.len(), 1);
    assert_eq!(hunks[0]["oldStart"], 1);
    assert_eq!(hunks[0]["newStart"], 1);

    // 2. new_file.txt (added)
    assert_eq!(files[1]["path"], "new_file.txt");
    assert_eq!(files[1]["change"], "added");
    assert_eq!(files[1]["kind"], "text");
    assert_eq!(files[1]["additions"], 2);
    assert_eq!(files[1]["deletions"], 0);

    // 3. deleted.txt (deleted)
    assert_eq!(files[2]["path"], "deleted.txt");
    assert_eq!(files[2]["change"], "deleted");
    assert_eq!(files[2]["additions"], 0);
    assert_eq!(files[2]["deletions"], 1);

    // 4. image.png (binary)
    assert_eq!(files[3]["path"], "image.png");
    assert_eq!(files[3]["kind"], "binary");
    assert_eq!(files[3]["hunks"].as_array().unwrap().len(), 0);
}

#[test]
fn test_parse_git_diff_bounded_drops_oversized_file_and_enforces_total_cap() {
    // Build a single file exceeding the 1 MiB per-file hunk cap (~1.2 MiB) plus a small neighbor file.
    let mut big_diff = String::from(
        "diff --git a/huge.txt b/huge.txt\n\
         new file mode 100644\n\
         --- /dev/null\n\
         +++ b/huge.txt\n\
         @@ -0,0 +1,1200 @@\n",
    );
    let payload_line = format!("+{}\n", "x".repeat(1024));
    for _ in 0..1200 {
        big_diff.push_str(&payload_line);
    }
    big_diff.push_str(
        "diff --git a/small.txt b/small.txt\n\
         new file mode 100644\n\
         --- /dev/null\n\
         +++ b/small.txt\n\
         @@ -0,0 +1,2 @@\n\
         +hello\n\
         +world\n",
    );

    let files = parse_git_diff_bounded(&big_diff, 4096).expect("oversized file should not trip total cap");
    assert_eq!(files.len(), 2);
    assert_eq!(files[0]["path"], "huge.txt");
    assert_eq!(files[0]["kind"], "too_large");
    assert_eq!(files[0]["additions"], 1200);
    assert_eq!(files[0]["hunks"].as_array().unwrap().len(), 0);

    assert_eq!(files[1]["path"], "small.txt");
    assert_eq!(files[1]["kind"], "text");
    assert_eq!(files[1]["additions"], 2);
    assert_eq!(files[1]["hunks"].as_array().unwrap().len(), 1);

    // When retained small files exceed max_total_bytes, parser short-circuits with None.
    assert!(parse_git_diff_bounded(&big_diff, 4).is_none());
}

#[test]
fn test_parse_git_diff_bounded_counts_crlf_bytes_accurately() {
    let crlf_diff = "diff --git a/crlf.txt b/crlf.txt\r\n\
                     new file mode 100644\r\n\
                     --- /dev/null\r\n\
                     +++ b/crlf.txt\r\n\
                     @@ -0,0 +1,2 @@\r\n\
                     +abcd\r\n\
                     +efgh\r\n";
    // Each hunk line is 5 bytes + \r\n (2 bytes) = 7 bytes -> 14 bytes total.
    assert!(
        parse_git_diff_bounded(crlf_diff, 13).is_none(),
        "CRLF lines must include CR in byte accounting (14 > 13)"
    );
    let files = parse_git_diff_bounded(crlf_diff, 14).expect("14-byte cap should fit 14-byte CRLF hunk");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["hunks"][0]["lines"], json!(["+abcd", "+efgh"]));
}

#[test]
fn test_run_git_bounded_enforces_byte_cap_timeout_spawn_and_success_grace() {
    let mut ok_cmd = std::process::Command::new("sh");
    ok_cmd.args(["-c", "printf hello"]);
    assert_eq!(
        run_git_bounded(ok_cmd, std::time::Duration::from_secs(5), 5),
        GitCmdOutput::Ok(b"hello".to_vec()),
        "exact byte cap boundary should succeed"
    );

    let mut over_by_one = std::process::Command::new("sh");
    over_by_one.args(["-c", "printf hello"]);
    assert_eq!(
        run_git_bounded(over_by_one, std::time::Duration::from_secs(5), 4),
        GitCmdOutput::TooLarge,
        "output exceeding byte cap by 1 byte should return TooLarge"
    );

    let missing_cmd = std::process::Command::new("/nonexistent_oopbot_git_bin_xyz");
    assert_eq!(
        run_git_bounded(missing_cmd, std::time::Duration::from_secs(5), 1024),
        GitCmdOutput::SpawnFailed
    );

    let mut huge_cmd = std::process::Command::new("sh");
    huge_cmd.args(["-c", "head -c 65536 /dev/zero"]);
    assert_eq!(
        run_git_bounded(huge_cmd, std::time::Duration::from_secs(5), 1024),
        GitCmdOutput::TooLarge
    );

    // Spawn a child + grandchild process group; both must be killed promptly on timeout.
    let pid_file = std::env::temp_dir().join(format!(
        "oopbot_git_grandchild_{}_{}.pid",
        std::process::id(),
        epoch_ms()
    ));
    let start = std::time::Instant::now();
    let mut slow_cmd = std::process::Command::new("sh");
    slow_cmd.args([
        "-c",
        &format!("sleep 30 & echo $! > '{}' && wait", pid_file.display()),
    ]);
    assert_eq!(
        run_git_bounded(slow_cmd, std::time::Duration::from_millis(300), 1024),
        GitCmdOutput::TimedOut
    );
    assert!(
        start.elapsed() < std::time::Duration::from_secs(2),
        "timed-out child and grandchild must be killed promptly"
    );
    let pid: u32 = std::fs::read_to_string(&pid_file)
        .expect("grandchild pid file must have been written before timeout")
        .trim()
        .parse()
        .expect("grandchild pid must be numeric");
    let alive = std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    assert!(!alive, "grandchild pid {} should have been killed", pid);
    let _ = std::fs::remove_file(&pid_file);

    // Success path with a background sleeper still holding stdout must respect success_join_grace
    // rather than hanging forever on reader_handle.join().
    let bg_start = std::time::Instant::now();
    let mut detached_stdout = std::process::Command::new("sh");
    detached_stdout.args(["-c", "sleep 3 & exit 0"]);
    assert_eq!(
        run_git_bounded_with_grace(
            detached_stdout,
            std::time::Duration::from_secs(5),
            1024,
            std::time::Duration::from_millis(120),
        ),
        GitCmdOutput::TimedOut
    );
    assert!(
        bg_start.elapsed() < std::time::Duration::from_secs(2),
        "success-path reader join must time out cleanly when stdout stays open"
    );
}

#[test]
fn test_run_git_mode_concurrent_detect_never_blocked_by_saturated_heavy_and_commits_lanes() {
    use std::sync::Condvar;

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();

    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let gate_server = Arc::clone(&gate);
    let blocked_started = Arc::new((Mutex::new(0usize), Condvar::new()));
    let blocked_started_server = Arc::clone(&blocked_started);

    let server_handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let reader = BufReader::new(stream.try_clone().unwrap());
        let writer = BufWriter::new(stream);
        run_git_mode_concurrent(reader, writer, move |req| {
            let id = req["id"].as_i64().unwrap_or(0);
            let kind = req["type"].as_str().unwrap_or("");
            if kind == "oopbot_git_changes" || kind == "oopbot_git_commits" {
                {
                    let (lock, cvar) = &*blocked_started_server;
                    let mut n = lock.lock().unwrap();
                    *n += 1;
                    cvar.notify_all();
                }
                let (lock, cvar) = &*gate_server;
                let mut open = lock.lock().unwrap();
                while !*open {
                    open = cvar.wait(open).unwrap();
                }
                Some(json!({ "type": format!("{}_result", kind), "id": id }))
            } else {
                Some(json!({ "type": "oopbot_git_detected", "id": id, "repo": true, "git": true }))
            }
        })
        .unwrap();
    });

    let mut client = std::net::TcpStream::connect(addr).unwrap();
    client
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    let mut client_reader = BufReader::new(client.try_clone().unwrap());

    let mut line = String::new();
    client_reader.read_line(&mut line).unwrap();
    assert!(line.contains("oopbot_git_ready"));

    // Saturate BOTH heavy lane (3 changes > 2 workers) AND commits lane (3 commits > 2 workers).
    for id in 1..=3 {
        writeln!(
            client,
            "{{\"type\":\"oopbot_git_changes\",\"id\":{},\"root\":\".\"}}",
            id
        )
        .unwrap();
    }
    for id in 4..=6 {
        writeln!(
            client,
            "{{\"type\":\"oopbot_git_commits\",\"id\":{},\"root\":\".\"}}",
            id
        )
        .unwrap();
    }
    client.flush().unwrap();

    // Wait until all 4 workers (2 heavy + 2 commits) are actively blocked.
    {
        let (lock, cvar) = &*blocked_started;
        let mut n = lock.lock().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while *n < 4 {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            assert!(!remaining.is_zero(), "heavy/commits workers did not start in time");
            let (guard, _) = cvar.wait_timeout(n, remaining).unwrap();
            n = guard;
        }
    }

    // Send detect requests while BOTH heavy and commits lanes are saturated -> must reply immediately!
    writeln!(
        client,
        "{{\"type\":\"oopbot_git_detect\",\"id\":10,\"root\":\".\"}}\n\
         {{\"type\":\"oopbot_git_detect\",\"id\":11,\"root\":\".\"}}"
    )
    .unwrap();
    client.flush().unwrap();

    let mut detect_ids = Vec::new();
    for _ in 0..2 {
        line.clear();
        client_reader.read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(line.trim()).unwrap();
        detect_ids.push(v["id"].as_i64().unwrap());
    }
    detect_ids.sort();
    assert_eq!(
        detect_ids,
        vec![10, 11],
        "detect must complete before blocked heavy and commits jobs"
    );

    // Release blocked jobs, close client write half, and verify all 6 replies drain cleanly.
    {
        let (lock, cvar) = &*gate;
        *lock.lock().unwrap() = true;
        cvar.notify_all();
    }
    client.shutdown(std::net::Shutdown::Write).unwrap();

    let mut rest_ids = Vec::new();
    loop {
        line.clear();
        let n = client_reader.read_line(&mut line).unwrap();
        if n == 0 {
            break;
        }
        let v: Value = serde_json::from_str(line.trim()).unwrap();
        rest_ids.push(v["id"].as_i64().unwrap());
    }
    rest_ids.sort();
    assert_eq!(rest_ids, vec![1, 2, 3, 4, 5, 6]);
    server_handle.join().unwrap();
}

#[test]
fn test_run_git_mode_concurrent_rejects_when_lane_queue_full() {
    use std::sync::Condvar;

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();

    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let gate_server = Arc::clone(&gate);
    let started = Arc::new((Mutex::new(0usize), Condvar::new()));
    let started_server = Arc::clone(&started);

    let server_handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let reader = BufReader::new(stream.try_clone().unwrap());
        let writer = BufWriter::new(stream);
        // max_queued_per_lane = 2: 2 active heavy workers + 2 queued -> 5th heavy request is rejected.
        run_git_mode_concurrent_with_cap(reader, writer, 2, move |req| {
            let id = req["id"].as_i64().unwrap_or(0);
            {
                let (lock, cvar) = &*started_server;
                let mut n = lock.lock().unwrap();
                *n += 1;
                cvar.notify_all();
            }
            let (lock, cvar) = &*gate_server;
            let mut open = lock.lock().unwrap();
            while !*open {
                open = cvar.wait(open).unwrap();
            }
            Some(json!({ "type": "oopbot_git_changes_result", "id": id, "ok": true }))
        })
        .unwrap();
    });

    let mut client = std::net::TcpStream::connect(addr).unwrap();
    client
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    let mut client_reader = BufReader::new(client.try_clone().unwrap());

    let mut line = String::new();
    client_reader.read_line(&mut line).unwrap();
    assert!(line.contains("oopbot_git_ready"));

    // Occupy both heavy workers first.
    writeln!(
        client,
        "{{\"type\":\"oopbot_git_changes\",\"id\":1,\"root\":\".\"}}\n\
         {{\"type\":\"oopbot_git_changes\",\"id\":2,\"root\":\".\"}}"
    )
    .unwrap();
    client.flush().unwrap();
    {
        let (lock, cvar) = &*started;
        let mut n = lock.lock().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while *n < 2 {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            assert!(!remaining.is_zero());
            let (guard, _) = cvar.wait_timeout(n, remaining).unwrap();
            n = guard;
        }
    }

    // 3rd & 4th fill the 2-item queue; 5th must immediately return queue-full error without blocking.
    writeln!(
        client,
        "{{\"type\":\"oopbot_git_changes\",\"id\":3,\"root\":\".\"}}\n\
         {{\"type\":\"oopbot_git_changes\",\"id\":4,\"root\":\".\"}}\n\
         {{\"type\":\"oopbot_git_changes\",\"id\":5,\"root\":\".\"}}"
    )
    .unwrap();
    client.flush().unwrap();

    line.clear();
    client_reader.read_line(&mut line).unwrap();
    let rejected: Value = serde_json::from_str(line.trim()).unwrap();
    assert_eq!(rejected["type"], "oopbot_git_changes_result");
    assert_eq!(rejected["id"], 5);
    assert_eq!(rejected["code"], "failed");
    assert!(rejected["error"].as_str().unwrap().contains("queue full"));

    // Release gate and drain remaining 4 accepted jobs.
    {
        let (lock, cvar) = &*gate;
        *lock.lock().unwrap() = true;
        cvar.notify_all();
    }
    client.shutdown(std::net::Shutdown::Write).unwrap();

    let mut ok_ids = Vec::new();
    loop {
        line.clear();
        if client_reader.read_line(&mut line).unwrap() == 0 {
            break;
        }
        let v: Value = serde_json::from_str(line.trim()).unwrap();
        ok_ids.push(v["id"].as_i64().unwrap());
    }
    ok_ids.sort();
    assert_eq!(ok_ids, vec![1, 2, 3, 4]);
    server_handle.join().unwrap();
}

#[test]
fn test_run_git_mode_concurrent_recovers_from_worker_panic_and_drains() {
    let input = concat!(
        "{\"type\":\"oopbot_git_changes\",\"id\":1,\"panic\":true}\n",
        "{\"type\":\"oopbot_git_changes\",\"id\":2}\n",
        "{\"type\":\"oopbot_git_detect\",\"id\":3,\"panic\":true}\n",
        "{\"type\":\"oopbot_git_detect\",\"id\":4}\n",
    );
    let cursor = Cursor::new(input.as_bytes());
    let raw = Arc::new(Mutex::new(Vec::new()));
    let res = run_git_mode_concurrent(cursor, SharedBuf(Arc::clone(&raw)), |req| {
        if req["panic"].as_bool().unwrap_or(false) {
            panic!("simulated worker panic");
        }
        Some(json!({ "type": "ok", "id": req["id"] }))
    });
    assert!(res.is_ok());

    let out = String::from_utf8_lossy(&raw.lock().unwrap()).to_string();
    let mut ids: Vec<i64> = out
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| v["id"].as_i64())
        .collect();
    ids.sort();
    assert_eq!(ids, vec![2, 4]);
}

#[test]
fn test_handle_git_changes_uncommitted_fast_path_and_untracked_path() {
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let repo = std::env::temp_dir().join(format!("oopbot_git_fastpath_{}_{}", epoch_ms(), seq));
    std::fs::create_dir_all(&repo).unwrap();
    let root = repo.to_string_lossy().to_string();

    let run = |args: &[&str]| {
        let st = std::process::Command::new("git")
            .args(["-C", &root])
            .args(args)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .status()
            .unwrap();
        assert!(st.success(), "git {:?} failed", args);
    };

    run(&["init", "-b", "main"]);
    std::fs::write(repo.join("tracked.txt"), "line1\nline2\n").unwrap();
    run(&["add", "tracked.txt"]);
    run(&["commit", "-m", "initial"]);

    // 1. Batched base ref lookup should resolve main in one for-each-ref call.
    assert_eq!(git_base_comparison_ref(&root).as_deref(), Some("main"));

    // 2. Tracked modification only (0 untracked files -> direct warm-index fast path).
    std::fs::write(repo.join("tracked.txt"), "line1\nline2_mod\nline3\n").unwrap();
    let res1 = handle_git_changes(&root, "uncommitted", false, None);
    assert_eq!(res1["tooLarge"], false);
    assert_eq!(res1["branch"], "main");
    let files1 = res1["files"].as_array().unwrap();
    assert_eq!(files1.len(), 1);
    assert_eq!(files1[0]["path"], "tracked.txt");
    let fp1 = res1["fingerprint"].as_str().unwrap().to_string();

    // Known fingerprint must short-circuit with unchanged: true.
    let res1_same = handle_git_changes(&root, "uncommitted", false, Some(&fp1));
    assert_eq!(res1_same["unchanged"], true);
    assert_eq!(res1_same["fingerprint"], fp1);

    // 3. Untracked file present -> targeted --pathspec-from-file scratch index path without mutating real index.
    std::fs::write(repo.join("brand_new.txt"), "hello untracked\n").unwrap();
    let res2 = handle_git_changes(&root, "uncommitted", false, Some(&fp1));
    assert_eq!(res2["tooLarge"], false);
    let paths2: Vec<&str> = res2["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["path"].as_str())
        .collect();
    assert!(paths2.contains(&"tracked.txt"));
    assert!(paths2.contains(&"brand_new.txt"));

    // Real git index must remain untouched (brand_new.txt still untracked).
    let status = std::process::Command::new("git")
        .args(["-C", &root, "status", "--porcelain"])
        .output()
        .unwrap();
    let status_text = String::from_utf8_lossy(&status.stdout);
    assert!(
        status_text.contains("?? brand_new.txt"),
        "scratch index must not mutate real repo index: {}",
        status_text
    );

    let _ = std::fs::remove_dir_all(&repo);
}

#[test]
fn test_run_git_loop_detect_and_changes() {
    let repo_root = env!("CARGO_MANIFEST_DIR");
    let input = format!(
        "{{\"type\":\"oopbot_git_detect\",\"id\":101,\"root\":\"{}\",\"trusted\":true}}\n\
         {{\"type\":\"oopbot_git_changes\",\"id\":103,\"root\":\"{}\",\"mode\":\"uncommitted\",\"ignoreWhitespace\":false}}\n\
         {{\"type\":\"oopbot_git_commits\",\"id\":104,\"root\":\"{}\"}}\n\
         {{\"type\":\"oopbot_git_commit_diff\",\"id\":105,\"root\":\"{}\",\"sha\":\"0000000000000000000000000000000000000000\",\"ignoreWhitespace\":false}}\n",
        repo_root, repo_root, repo_root, repo_root
    );
    let cursor = Cursor::new(input.into_bytes());
    let mut output = Vec::new();

    let res = run_git_loop(cursor, &mut output);
    assert!(res.is_ok());

    let out_str = String::from_utf8_lossy(&output);
    assert!(out_str.contains("oopbot_git_ready"));
    assert!(out_str.contains("oopbot_git_detected"));
    assert!(out_str.contains("\"repo\":true"));
    assert!(out_str.contains("\"git\":true"));
    assert!(out_str.contains("oopbot_git_changes_result"));
    assert!(out_str.contains("fingerprint"));
    assert!(out_str.contains("oopbot_git_commits_result"));
    assert!(out_str.contains("oopbot_git_commit_diff_result"));
    assert!(out_str.contains("commit_not_found"));
}

#[test]
fn test_read_json_file_standard() {
    let temp_dir = std::env::temp_dir().join(format!("oopbot_test_{}", epoch_ms()));
    let oopbot_dir = temp_dir.join(".oopbot");
    let _ = std::fs::create_dir_all(&oopbot_dir);

    let oopbot_auth = oopbot_dir.join("auth.json");
    std::fs::write(&oopbot_auth, r#"{"test_provider":{"apiKey":"my-secret-456"}}"#).unwrap();
    let val = read_json_file(&oopbot_auth);
    assert_eq!(val["test_provider"]["apiKey"], "my-secret-456");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

fn spawn_mock_release_server(
    routes: Vec<(String, u16, Vec<u8>)>,
    max_requests: usize,
) -> (
    String,
    Arc<std::sync::atomic::AtomicUsize>,
    std::thread::JoinHandle<()>,
) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let hits_clone = Arc::clone(&hits);

    let handle = std::thread::spawn(move || {
        use std::io::Read;
        for _ in 0..max_requests {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            hits_clone.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut buf = [0u8; 2048];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let path = req
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("/");
            let (status, body) = routes
                .iter()
                .find(|(p, _, _)| p == path)
                .map(|(_, s, b)| (*s, b.as_slice()))
                .unwrap_or((404, b"not found".as_slice()));
            let reason = if status == 200 { "OK" } else { "Not Found" };
            let header = format!(
                "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                status,
                reason,
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(body);
            let _ = stream.flush();
        }
    });
    (base_url, hits, handle)
}

fn write_fake_oopbot(path: &Path, version: &str) {
    let body = format!("#!/bin/sh\necho \"oopbot {}\"\n", version);
    atomic_write_binary(path, body.as_bytes()).unwrap();
}

#[tokio::test]
async fn test_ensure_oopbot_upgrades_stale_primary_and_secondary_from_release() {
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_dir = std::env::temp_dir().join(format!("oopbot_ensure_upg_{}_{}", epoch_ms(), seq));
    let primary = temp_dir.join("usr/bin/oopbot");
    let secondary = temp_dir.join("root/bin/oopbot");
    let version_file = temp_dir.join("root/bin/oopbot.version");
    write_fake_oopbot(&primary, "0.5.2");
    write_fake_oopbot(&secondary, "0.5.2");
    std::fs::write(&version_file, "0.5.2\n").unwrap();

    let new_script = b"#!/bin/sh\necho \"oopbot 0.5.4\"\n".to_vec();
    let (base_url, hits, server) = spawn_mock_release_server(
        vec![("/v0.5.4/oopbot".to_string(), 200, new_script)],
        1,
    );
    let urls = vec![
        format!("{}/v0.5.4/oopbot", base_url),
        format!("{}/latest/oopbot", base_url),
    ];
    let mut logs = Vec::new();
    let res = ensure_oopbot_binary_with(
        "0.5.2",
        "0.5.4",
        false,
        &primary,
        std::slice::from_ref(&secondary),
        &urls,
        |line| logs.push(line.to_string()),
    )
    .await;

    server.join().unwrap();
    assert_eq!(res, Ok("0.5.4".to_string()));
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(read_oopbot_binary_version(&primary).as_deref(), Some("0.5.4"));
    assert_eq!(read_oopbot_binary_version(&secondary).as_deref(), Some("0.5.4"));
    assert_eq!(std::fs::read_to_string(&version_file).unwrap().trim(), "0.5.4");
    assert!(!logs.is_empty());

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn test_ensure_oopbot_falls_back_on_404_and_rejects_version_mismatch() {
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_dir = std::env::temp_dir().join(format!("oopbot_ensure_fb_{}_{}", epoch_ms(), seq));
    let primary = temp_dir.join("usr/bin/oopbot");
    write_fake_oopbot(&primary, "0.5.2");

    // 1. Primary tag 404 -> falls back to latest 200 with matching version
    let new_script = b"#!/bin/sh\necho \"oopbot 0.5.4\"\n".to_vec();
    let (base_url, hits, server) = spawn_mock_release_server(
        vec![("/latest/oopbot".to_string(), 200, new_script)],
        2,
    );
    let urls = vec![
        format!("{}/v0.5.4/oopbot", base_url),
        format!("{}/latest/oopbot", base_url),
    ];
    let res = ensure_oopbot_binary_with(
        "0.5.2",
        "0.5.4",
        false,
        &primary,
        &[],
        &urls,
        |_| {},
    )
    .await;
    server.join().unwrap();
    assert_eq!(res, Ok("0.5.4".to_string()));
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(read_oopbot_binary_version(&primary).as_deref(), Some("0.5.4"));

    // 2. Mismatched version from server fails closed with upgrade_failed and keeps 0.5.4 intact
    let wrong_script = b"#!/bin/sh\necho \"oopbot 0.5.3\"\n".to_vec();
    let (bad_url, _bad_hits, bad_server) = spawn_mock_release_server(
        vec![("/v0.5.5/oopbot".to_string(), 200, wrong_script)],
        1,
    );
    let err = ensure_oopbot_binary_with(
        "0.5.4",
        "0.5.5",
        false,
        &primary,
        &[],
        &[format!("{}/v0.5.5/oopbot", bad_url)],
        |_| {},
    )
    .await
    .unwrap_err();
    bad_server.join().unwrap();
    assert_eq!(err.code, "upgrade_failed");
    assert_eq!(read_oopbot_binary_version(&primary).as_deref(), Some("0.5.4"));

    // 3. Unreachable endpoint reports npm_offline and keeps 0.5.4 intact
    let dead_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_port = dead_listener.local_addr().unwrap().port();
    drop(dead_listener);
    let offline_err = ensure_oopbot_binary_with(
        "0.5.4",
        "0.5.5",
        false,
        &primary,
        &[],
        &[format!("http://127.0.0.1:{}/v0.5.5/oopbot", dead_port)],
        |_| {},
    )
    .await
    .unwrap_err();
    assert_eq!(offline_err.code, "npm_offline");
    assert_eq!(read_oopbot_binary_version(&primary).as_deref(), Some("0.5.4"));

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn test_ensure_oopbot_skips_download_when_version_matches_and_syncs_secondary() {
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_dir = std::env::temp_dir().join(format!("oopbot_ensure_skip_{}_{}", epoch_ms(), seq));
    let primary = temp_dir.join("usr/bin/oopbot");
    let secondary = temp_dir.join("root/bin/oopbot");
    write_fake_oopbot(&primary, "0.5.4");
    write_fake_oopbot(&secondary, "0.5.2");

    let (base_url, hits, server) = spawn_mock_release_server(vec![], 0);
    server.join().unwrap();
    let urls = vec![format!("{}/v0.5.4/oopbot", base_url)];
    let res = ensure_oopbot_binary_with(
        "0.5.4",
        "0.5.4",
        false,
        &primary,
        std::slice::from_ref(&secondary),
        &urls,
        |_| {},
    )
    .await;

    assert_eq!(res, Ok("0.5.4".to_string()));
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(read_oopbot_binary_version(&secondary).as_deref(), Some("0.5.4"));

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_check_rpc_expected_version() {
    assert!(check_rpc_expected_version(&json!({}), "0.5.4").is_none());
    assert!(check_rpc_expected_version(&json!({ "expectedVersion": "0.5.4" }), "0.5.4").is_none());

    let refusal = check_rpc_expected_version(&json!({ "expectedVersion": "0.5.5" }), "0.5.4").unwrap();
    assert_eq!(refusal["type"], "oopbot_result");
    assert_eq!(refusal["ok"], false);
    assert_eq!(refusal["code"], "oopbot_version");
    assert_eq!(refusal["i18n"]["key"], "agent_version_mismatch");
}

#[test]
fn test_read_oopbot_binary_version_detail_diagnostics() {
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_dir = std::env::temp_dir().join(format!("oopbot_ver_diag_{}_{}", epoch_ms(), seq));
    std::fs::create_dir_all(&temp_dir).unwrap();

    let missing = temp_dir.join("missing");
    assert!(read_oopbot_binary_version_detail(&missing).unwrap_err().contains("metadata failed"));

    let empty = temp_dir.join("empty");
    std::fs::write(&empty, b"").unwrap();
    assert_eq!(
        read_oopbot_binary_version_detail(&empty).unwrap_err(),
        "binary is missing or empty"
    );

    let fail_script = temp_dir.join("fail");
    atomic_write_binary(&fail_script, b"#!/bin/sh\necho boom >&2\nexit 2\n").unwrap();
    let fail_err = read_oopbot_binary_version_detail(&fail_script).unwrap_err();
    assert!(fail_err.contains("exited with"));
    assert!(fail_err.contains("boom"));

    let bad_out = temp_dir.join("bad_out");
    atomic_write_binary(&bad_out, b"#!/bin/sh\necho not-oopbot\n").unwrap();
    let bad_err = read_oopbot_binary_version_detail(&bad_out).unwrap_err();
    assert!(bad_err.contains("unexpected --version output"));

    let busy_err = std::io::Error::from(std::io::ErrorKind::ExecutableFileBusy);
    assert!(is_executable_file_busy(&busy_err));

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_read_oopbot_binary_version_concurrent_fork_resilience() {
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_dir = std::env::temp_dir().join(format!("oopbot_ver_fork_{}_{}", epoch_ms(), seq));
    std::fs::create_dir_all(&temp_dir).unwrap();

    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_bg = Arc::clone(&stop);
    let forker = std::thread::spawn(move || {
        while !stop_bg.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = std::process::Command::new("sh").arg("-c").arg(":").status();
        }
    });

    for i in 0..25 {
        let bin = temp_dir.join(format!("oopbot_{}", i));
        write_fake_oopbot(&bin, "0.5.4");
        let ver = read_oopbot_binary_version_detail(&bin).unwrap();
        assert_eq!(ver, "0.5.4");
    }

    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    forker.join().unwrap();
    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn test_pkg_version_0527_rejects_0510_rpc_and_upgrades_0510_binary() {
    let pkg_ver = env!("CARGO_PKG_VERSION");
    assert_eq!(pkg_ver, "0.5.32");

    let refusal = check_rpc_expected_version(&json!({ "expectedVersion": pkg_ver }), "0.5.10").unwrap();
    assert_eq!(refusal["ok"], false);
    assert_eq!(refusal["code"], "oopbot_version");

    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_dir = std::env::temp_dir().join(format!("oopbot_ensure_0511_{}_{}", epoch_ms(), seq));
    let primary = temp_dir.join("usr/bin/oopbot");
    let secondary = temp_dir.join("root/bin/oopbot");
    let version_file = temp_dir.join("root/bin/oopbot.version");
    write_fake_oopbot(&primary, "0.5.10");
    write_fake_oopbot(&secondary, "0.5.10");
    std::fs::write(&version_file, "0.5.10\n").unwrap();

    let new_script = format!("#!/bin/sh\necho \"oopbot {}\"\n", pkg_ver).into_bytes();
    let (base_url, hits, server) = spawn_mock_release_server(
        vec![(format!("/v{}/oopbot", pkg_ver), 200, new_script)],
        1,
    );
    let urls = vec![format!("{}/v{}/oopbot", base_url, pkg_ver)];
    let res = ensure_oopbot_binary_with(
        "0.5.10",
        pkg_ver,
        false,
        &primary,
        std::slice::from_ref(&secondary),
        &urls,
        |_| {},
    )
    .await;
    server.join().unwrap();

    assert_eq!(res, Ok(pkg_ver.to_string()));
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(read_oopbot_binary_version(&primary).as_deref(), Some(pkg_ver));
    assert_eq!(read_oopbot_binary_version(&secondary).as_deref(), Some(pkg_ver));
    assert_eq!(std::fs::read_to_string(&version_file).unwrap().trim(), pkg_ver);

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn reg005_auth_status_oauth_unrestricted_scope_and_corrupt_json_errors() {
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_dir = std::env::temp_dir().join(format!("oopbot_auth_reg005_{}_{}", epoch_ms(), seq));
    std::fs::create_dir_all(&temp_dir).unwrap();

    // 1. OAuth credentials for anthropic, unrestricted empty enabledModels, no OOPBOT_API_KEY leak
    std::fs::write(
        temp_dir.join("auth.json"),
        json!({
            "anthropic": { "type": "oauth", "access": "oauth-access-token-123" },
            "openrouter": { "type": "api_key", "apiKey": "sk-or-1" }
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        temp_dir.join("settings.json"),
        json!({ "enabledModels": [] }).to_string(),
    )
    .unwrap();

    let res = handle_auth_status(&temp_dir);
    assert_eq!(res["ok"], true);
    assert!(res["data"]["scope"].is_null(), "empty enabledModels must emit null scope");
    let builtin = res["data"]["builtin"].as_array().unwrap();
    let anthropic = builtin.iter().find(|p| p["id"] == "anthropic").unwrap();
    assert_eq!(anthropic["configured"], true);
    assert_eq!(anthropic["type"], "oauth");
    assert!(anthropic["enabled"].is_null(), "unrestricted scope must leave builtin[].enabled null");

    let zai = builtin.iter().find(|p| p["id"] == "zai").unwrap();
    assert_eq!(zai["configured"], false);
    assert!(zai["type"].is_null());

    // 2. Non-empty glob pattern in enabledModels activates scope + builtin[].enabled arrays
    std::fs::write(
        temp_dir.join("settings.json"),
        json!({ "enabledModels": ["anthropic/claude-*"] }).to_string(),
    )
    .unwrap();
    let scoped_res = handle_auth_status(&temp_dir);
    let scoped_builtin = scoped_res["data"]["builtin"].as_array().unwrap();
    let scoped_anthropic = scoped_builtin.iter().find(|p| p["id"] == "anthropic").unwrap();
    assert!(!scoped_anthropic["enabled"].as_array().unwrap().is_empty());
    let scoped_google = scoped_builtin.iter().find(|p| p["id"] == "google").unwrap();
    assert_eq!(scoped_google["enabled"].as_array().unwrap().len(), 0);

    // 3. Corrupt JSON surfaces modelsError & settingsError instead of silent empty state
    std::fs::write(temp_dir.join("models.json"), "{bad json").unwrap();
    std::fs::write(temp_dir.join("settings.json"), "not-an-object").unwrap();
    let err_res = handle_auth_status(&temp_dir);
    assert!(err_res["data"]["modelsError"].as_str().unwrap().contains("Invalid JSON"));
    assert!(err_res["data"]["settingsError"].as_str().unwrap().contains("Invalid JSON"));

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn reg008_local_models_sync_uses_oopbot_local_only_compaction_and_changed_flag() {
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_dir = std::env::temp_dir().join(format!("oopbot_local_reg008_{}_{}", epoch_ms(), seq));
    std::fs::create_dir_all(&temp_dir).unwrap();

    let params = json!({
        "baseUrl": "http://127.0.0.1:11434/v1",
        "apiKey": "no-api-key",
        "models": [
            { "id": "qwen2.5-7b", "name": "Qwen 2.5", "contextWindow": 16384, "maxTokens": 2048 }
        ]
    });

    let first = handle_local_models_sync(&temp_dir, &params);
    assert_eq!(first["ok"], true);
    assert_eq!(first["data"]["changed"], true);

    let models_doc = read_json_file(&temp_dir.join("models.json"));
    assert!(models_doc["providers"].get("oopbot-local").is_some());
    assert_eq!(
        models_doc["providers"]["oopbot-local"]["compat"]["sendSessionAffinityHeaders"],
        true
    );
    assert_eq!(
        models_doc["providers"]["oopbot-local"]["models"][0]["cost"]["input"],
        0
    );

    let settings_doc = read_json_file(&temp_dir.join("settings.json"));
    let ov = &settings_doc["compaction"]["modelOverrides"]["oopbot-local/qwen2.5-7b"];
    assert_eq!(ov["reserveTokens"], 2048 + 4096);
    assert_eq!(ov["keepRecentTokens"], 16384 / 16);

    // Repeat with identical params must report changed: false
    let second = handle_local_models_sync(&temp_dir, &params);
    assert_eq!(second["ok"], true);
    assert_eq!(second["data"]["changed"], false);

    // Empty list removes provider and compaction override
    let cleared = handle_local_models_sync(
        &temp_dir,
        &json!({ "baseUrl": "http://127.0.0.1:11434/v1", "apiKey": "", "models": [] }),
    );
    assert_eq!(cleared["data"]["changed"], true);
    let models_after = read_json_file(&temp_dir.join("models.json"));
    assert!(models_after["providers"].get("oopbot-local").is_none());
    let settings_after = read_json_file(&temp_dir.join("settings.json"));
    assert!(settings_after["compaction"].get("modelOverrides").is_none());

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn reg009_list_sessions_parses_iso_timestamp_tracks_renames_and_subagents() {
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_dir = std::env::temp_dir().join(format!("oopbot_sess_reg009_{}_{}", epoch_ms(), seq));
    let sess_dir = temp_dir.join("sessions").join("proj");
    std::fs::create_dir_all(sess_dir.join("subagents").join("s-iso")).unwrap();

    let main_file = sess_dir.join("chat.jsonl");
    let lines = [
        json!({
            "type": "session",
            "id": "s-iso",
            "cwd": temp_dir.to_string_lossy(),
            "timestamp": "2026-10-15T14:30:00.500Z",
            "name": "Initial Name"
        })
        .to_string(),
        json!({
            "type": "session_info",
            "name": "Renamed Session Title"
        })
        .to_string(),
        json!({
            "type": "message",
            "message": { "role": "user", "content": "Hello" }
        })
        .to_string(),
    ]
    .join("\n");
    std::fs::write(&main_file, format!("{}\n", lines)).unwrap();

    // Create a subagent transcript under sessions/proj/subagents/s-iso/ (must NOT be listed as top-level session!)
    std::fs::write(
        sess_dir.join("subagents").join("s-iso").join("child1.jsonl"),
        json!({ "type": "session", "id": "sub-1", "cwd": temp_dir.to_string_lossy() }).to_string(),
    )
    .unwrap();

    let res = handle_list_sessions(&temp_dir, "/home");
    let sessions = res["data"]["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["id"], "s-iso");
    assert_eq!(sessions[0]["name"], "Renamed Session Title");
    assert_eq!(sessions[0]["subagents"], 1);
    // 2026-10-15T14:30:00.500Z in epoch ms (1792074600500)
    assert_eq!(
        sessions[0]["created"],
        parse_iso_to_epoch_ms("2026-10-15T14:30:00.500Z").unwrap()
    );

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn reg010_save_attachments_and_files_containment_reject_traversal() {
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_dir = std::env::temp_dir().join(format!("oopbot_sec_reg010_{}_{}", epoch_ms(), seq));
    let workspace = temp_dir.join("ws");
    let outside = temp_dir.join("outside");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), "top-secret").unwrap();

    // 1. Attachments validation & safe filename + deduplication
    let missing = handle_save_attachments(&json!({}), &temp_dir);
    assert_eq!(missing["ok"], false);
    assert_eq!(missing["code"], "bad_params");

    let bad_b64 = handle_save_attachments(
        &json!({ "files": [{ "name": "a.txt", "data": "!!!" }] }),
        &temp_dir,
    );
    assert_eq!(bad_b64["ok"], false);
    assert_eq!(bad_b64["code"], "bad_params");

    let saved = handle_save_attachments(
        &json!({
            "files": [
                { "name": "../../.hidden.txt", "data": "SGVsbG8=" },
                { "name": "..\\..\\hidden.txt", "data": "V29ybGQ=" }
            ]
        }),
        &temp_dir,
    );
    assert_eq!(saved["ok"], true);
    let paths = saved["data"]["paths"].as_array().unwrap();
    assert_eq!(paths.len(), 2);
    let p0 = PathBuf::from(paths[0].as_str().unwrap());
    let p1 = PathBuf::from(paths[1].as_str().unwrap());
    assert_eq!(p0.file_name().unwrap(), "hidden.txt");
    assert_eq!(p1.file_name().unwrap(), "hidden-2.txt");
    assert!(p0.starts_with(std::fs::canonicalize(temp_dir.join("attachments")).unwrap()));

    // 2. Files loop blocks .. traversal and escaping symlinks
    #[cfg(unix)]
    let _ = std::os::unix::fs::symlink(outside.join("secret.txt"), workspace.join("escape_link.txt"));

    let ws_str = workspace.to_string_lossy();
    let reqs = format!(
        "{{\"type\":\"oopbot_files_read\",\"id\":1,\"root\":\"{}\",\"path\":\"../outside/secret.txt\"}}\n\
         {{\"type\":\"oopbot_files_read\",\"id\":2,\"root\":\"{}\",\"path\":\"escape_link.txt\"}}\n\
         {{\"type\":\"oopbot_files_list\",\"id\":3,\"root\":\"{}\",\"path\":\".\"}}\n\
         {{\"type\":\"oopbot_files_mkdir\",\"id\":4,\"root\":\"{}\",\"path\":\"..\",\"name\":\"bad\"}}\n",
        ws_str, ws_str, ws_str, ws_str
    );
    let mut out = Vec::new();
    run_files_loop(&ws_str, Cursor::new(reqs.into_bytes()), &mut out).unwrap();
    let out_str = String::from_utf8_lossy(&out);
    let lines: Vec<Value> = out_str
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .collect();

    let r1 = lines.iter().find(|v| v["id"] == 1).unwrap();
    assert_eq!(r1["errorCode"], "outside_workspace");

    #[cfg(unix)]
    {
        let r2 = lines.iter().find(|v| v["id"] == 2).unwrap();
        assert_eq!(r2["errorCode"], "outside_workspace");
        let r3 = lines.iter().find(|v| v["id"] == 3).unwrap();
        assert_eq!(r3["entries"].as_array().unwrap().len(), 0);
    }

    let r4 = lines.iter().find(|v| v["id"] == 4).unwrap();
    assert_eq!(r4["errorCode"], "outside_workspace");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn reg004_backups_create_list_restore_delete_and_fail_closed_on_corrupt_or_bad_name() {
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root_dir =
        std::env::temp_dir().join(format!("oopbot_bkp_reg004_{}_{}", epoch_ms(), seq));
    let config_dir = root_dir.join("agent");
    std::fs::create_dir_all(config_dir.join("sessions/proj")).unwrap();
    std::fs::write(config_dir.join("settings.json"), r#"{"defaultProvider":"google"}"#).unwrap();
    std::fs::write(config_dir.join("sessions/proj/s1.jsonl"), "live-session").unwrap();
    std::fs::write(config_dir.join("oopbot-debug.log"), "keep-me-log").unwrap();

    let mut progress_msgs = Vec::new();
    let created = handle_backup_create(&config_dir, &mut |line, _key, _count| {
        progress_msgs.push(line.to_string());
    });
    assert_eq!(created["ok"], true);
    let backup = &created["data"]["backup"];
    let bkp_name = backup["name"].as_str().unwrap().to_string();
    assert!(bkp_name.starts_with("oopbot-config-"));
    assert!(bkp_name.ends_with(".tar.gz"));
    assert!(backup["size"].as_u64().unwrap() > 0);
    assert!(backup["error"].is_null());

    let listed = handle_list_backups(&config_dir);
    assert_eq!(listed["ok"], true);
    let arr = listed["data"]["backups"].as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["name"], bkp_name);

    // Mutate settings and verify restore restores settings while keeping sessions/logs
    std::fs::write(config_dir.join("settings.json"), r#"{"defaultProvider":"corrupted"}"#).unwrap();
    std::fs::write(config_dir.join("extra.txt"), "remove-on-restore").unwrap();
    let restored = handle_backup_restore(
        &config_dir,
        &json!({ "name": bkp_name }),
        &mut |_, _, _| {},
    );
    assert_eq!(restored["ok"], true);
    assert_eq!(
        std::fs::read_to_string(config_dir.join("settings.json")).unwrap(),
        r#"{"defaultProvider":"google"}"#
    );
    assert!(!config_dir.join("extra.txt").exists());
    assert_eq!(
        std::fs::read_to_string(config_dir.join("sessions/proj/s1.jsonl")).unwrap(),
        "live-session"
    );
    assert_eq!(
        std::fs::read_to_string(config_dir.join("oopbot-debug.log")).unwrap(),
        "keep-me-log"
    );

    // Corrupt archive is listed with error and rejected on restore
    let bkp_dir = backups_dir(&config_dir);
    std::fs::write(bkp_dir.join("corrupt.tar.gz"), b"not-a-gzip").unwrap();
    let listed_with_bad = handle_list_backups(&config_dir);
    let bad_entry = listed_with_bad["data"]["backups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["name"] == "corrupt.tar.gz")
        .unwrap();
    assert!(bad_entry["error"].as_str().is_some());

    let restore_corrupt =
        handle_backup_restore(&config_dir, &json!({ "name": "corrupt.tar.gz" }), &mut |_, _, _| {});
    assert_eq!(restore_corrupt["ok"], false);
    assert_eq!(restore_corrupt["code"], "bad_backup");

    // Unsafe name rejected
    let bad_del = handle_backup_delete(&config_dir, &json!({ "name": "../evil.tar.gz" }));
    assert_eq!(bad_del["ok"], false);
    assert_eq!(bad_del["code"], "bad_name");

    let ok_del = handle_backup_delete(&config_dir, &json!({ "name": bkp_name }));
    assert_eq!(ok_del["ok"], true);
    assert!(!bkp_dir.join(&bkp_name).exists());

    let _ = std::fs::remove_dir_all(&root_dir);
}

#[test]
fn reg004_subagent_sessions_reads_oopbot_subagent_transcripts_and_ignores_unrelated() {
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let config_dir =
        std::env::temp_dir().join(format!("oopbot_sub_reg004_{}_{}", epoch_ms(), seq));
    let proj_dir = config_dir.join("sessions/proj");
    std::fs::create_dir_all(proj_dir.join("subagents/parent1")).unwrap();

    let parent_file = proj_dir.join("parent.jsonl");
    std::fs::write(
        &parent_file,
        json!({ "type": "session", "id": "parent1", "timestamp": "2026-10-15T10:00:00.000Z" })
            .to_string(),
    )
    .unwrap();

    let sub_file = proj_dir.join("subagents/parent1/run1.jsonl");
    let sub_lines = [
        json!({ "type": "session", "id": "sub_a", "timestamp": "2026-10-15T10:01:00.000Z" })
            .to_string(),
        json!({
            "type": "custom",
            "customType": "oopbot-subagent",
            "data": { "toolCallId": "call_1", "agent": "research", "description": "Audit files" }
        })
        .to_string(),
        json!({ "type": "message", "message": { "role": "user", "content": "hi" } }).to_string(),
    ]
    .join("\n");
    std::fs::write(&sub_file, format!("{}\n", sub_lines)).unwrap();
    // Unrelated file without oopbot-subagent link must be ignored
    std::fs::write(
        proj_dir.join("subagents/parent1/orphan.jsonl"),
        json!({ "type": "session", "id": "sub_b" }).to_string(),
    )
    .unwrap();

    let res = handle_subagent_sessions(
        &config_dir,
        &json!({ "path": parent_file.to_string_lossy() }),
    );
    assert_eq!(res["ok"], true);
    let list = res["data"]["sessions"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["toolCallId"], "call_1");
    assert_eq!(list[0]["agent"], "research");
    assert_eq!(list[0]["description"], "Audit files");
    assert_eq!(list[0]["messageCount"], 1);
    assert_eq!(
        list[0]["created"],
        parse_iso_to_epoch_ms("2026-10-15T10:01:00.000Z").unwrap()
    );

    let _ = std::fs::remove_dir_all(&config_dir);
}

#[test]
fn reg004_remote_hosts_save_workspace_remove_and_fail_closed() {
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root_dir =
        std::env::temp_dir().join(format!("oopbot_rem_reg004_{}_{}", epoch_ms(), seq));
    let config_dir = root_dir.join("agent");
    let home_dir = root_dir.join("home");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::create_dir_all(&home_dir).unwrap();
    let home_str = home_dir.to_string_lossy().to_string();

    // Validation error maps to remote_host_invalid + field
    let invalid = handle_remote_host_save(
        &config_dir,
        &home_str,
        &json!({ "host": { "name": "", "auth": "key", "address": "u@h", "port": 22 } }),
    );
    assert_eq!(invalid["ok"], false);
    assert_eq!(invalid["code"], "remote_host_invalid");
    assert_eq!(invalid["i18n"]["args"]["field"], "name");

    // Save valid host -> returns host.id & writes hosts.json + ssh/config
    let saved = handle_remote_host_save(
        &config_dir,
        &home_str,
        &json!({ "host": { "name": "Dev Box", "auth": "key", "address": "dev@example.com", "port": 2222 } }),
    );
    assert_eq!(saved["ok"], true);
    let host_id = saved["data"]["host"]["id"].as_str().unwrap().to_string();
    assert_eq!(host_id.len(), 12);

    // Create remote workspace stand-in
    let ws = handle_remote_workspace(
        &config_dir,
        &json!({ "hostId": host_id, "path": "/home/dev/proj/" }),
    );
    assert_eq!(ws["ok"], true);
    let cwd = ws["data"]["cwd"].as_str().unwrap().to_string();
    assert!(Path::new(&cwd).join("remote.json").is_file());

    // Remote stand-in rejects silent local attachment write
    let att_err = handle_save_attachments(
        &json!({
            "cwd": cwd,
            "files": [{ "name": "a.txt", "data": "SGVsbG8=" }]
        }),
        &config_dir,
    );
    assert_eq!(att_err["ok"], false);
    assert_eq!(att_err["code"], "remote_not_connected");

    let listed = handle_remote_hosts(&config_dir, &home_str);
    assert_eq!(listed["data"]["hosts"].as_array().unwrap().len(), 1);
    assert_eq!(listed["data"]["workspaces"].as_array().unwrap().len(), 1);

    let status = handle_remote_status(&config_dir, &json!({ "ids": [&host_id] }));
    assert_eq!(status["data"]["connected"][&host_id], false);

    // Removing host retains workspace stand-ins for archived chats
    let removed = handle_remote_host_remove(&config_dir, &home_str, &json!({ "id": host_id }));
    assert_eq!(removed["ok"], true);
    let listed_after = handle_remote_hosts(&config_dir, &home_str);
    assert_eq!(listed_after["data"]["hosts"].as_array().unwrap().len(), 0);
    assert_eq!(listed_after["data"]["workspaces"].as_array().unwrap().len(), 1);

    let _ = std::fs::remove_dir_all(&root_dir);
}

#[test]
fn reg007_terminal_pty_echo_and_resize_without_tmp_hardcode() {
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_dir =
        std::env::temp_dir().join(format!("oopbot_term_reg007_{}_{}", epoch_ms(), seq));
    let prefix_bin = temp_dir.join("usr/bin");
    std::fs::create_dir_all(&prefix_bin).unwrap();
    std::fs::write(prefix_bin.join("bash"), b"#!/bin/sh\n").unwrap();

    let (resolved, args) = resolve_terminal_shell_with(
        None,
        Some(&temp_dir.join("usr").to_string_lossy()),
    );
    assert!(resolved.ends_with("/usr/bin/bash"));
    assert_eq!(args, vec!["-l"]);

    #[cfg(unix)]
    {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let cwd_str = temp_dir.to_string_lossy().to_string();

        let client = std::net::TcpStream::connect(addr).unwrap();
        let (server_stream, _) = listener.accept().unwrap();

        let srv_read = std::io::BufReader::new(server_stream.try_clone().unwrap());
        let srv_write = std::io::BufWriter::new(server_stream);

        let server_handle = std::thread::spawn(move || {
            run_terminal_loop(
                json!({ "cwd": cwd_str, "rows": 24, "cols": 80 }),
                srv_read,
                srv_write,
            )
            .unwrap();
        });

        let mut cli_read = std::io::BufReader::new(client.try_clone().unwrap());
        let mut cli_write = client;

        let cmd_b64 = encode_base64(b"stty size; printf 'PTY_OK\\n'; exit\n");
        let resize_msg = json!({ "type": "resize", "rows": 42, "cols": 111 }).to_string();
        let input_msg = json!({ "type": "input", "data": cmd_b64 }).to_string();
        writeln!(cli_write, "{}", resize_msg).unwrap();
        writeln!(cli_write, "{}", input_msg).unwrap();
        cli_write.flush().unwrap();

        let mut captured = String::new();
        let mut saw_exit = false;
        let mut line = String::new();
        while let Ok(n) = std::io::BufRead::read_line(&mut cli_read, &mut line) {
            if n == 0 {
                break;
            }
            if let Ok(v) = serde_json::from_str::<Value>(line.trim()) {
                match v["type"].as_str() {
                    Some("output") => {
                        if let Some(d) = v["data"].as_str().and_then(decode_base64) {
                            captured.push_str(&String::from_utf8_lossy(&d));
                        }
                    }
                    Some("oopbot_exit") => {
                        saw_exit = true;
                        break;
                    }
                    _ => {}
                }
            }
            line.clear();
        }

        drop(cli_write);
        server_handle.join().unwrap();
        assert!(saw_exit, "terminal must emit oopbot_exit");
        assert!(captured.contains("PTY_OK"), "PTY output missed marker: {}", captured);
        assert!(captured.contains("42 111"), "PTY TIOCSWINSZ resize did not propagate: {}", captured);
    }

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn reg_err_host_config_write_failures_return_io_error_instead_of_ok_true() {
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_dir = std::env::temp_dir().join(format!("oopbot_host_io_err_{}_{}", epoch_ms(), seq));
    std::fs::create_dir_all(&temp_dir).unwrap();

    // Place directories at models.json, settings.json, auth.json so rename/write deterministically fails
    std::fs::create_dir_all(temp_dir.join("models.json")).unwrap();
    std::fs::create_dir_all(temp_dir.join("settings.json")).unwrap();
    std::fs::create_dir_all(temp_dir.join("auth.json")).unwrap();

    let prov = handle_provider_save(
        &temp_dir,
        &json!({ "id": "custom", "baseUrl": "https://example.com/v1", "apiKey": "sk-1", "models": [] }),
    );
    assert_eq!(prov["ok"], false);
    assert_eq!(prov["code"], "io_error");

    let def = handle_save_default_model(
        &temp_dir,
        &json!({ "provider": "google", "modelId": "gemini-2.5-flash" }),
    );
    assert_eq!(def["ok"], false);
    assert_eq!(def["code"], "io_error");

    // Seed valid JSON object check for logout: use read-only directory blocker
    let logout_dir = temp_dir.join("logout_ro");
    std::fs::create_dir_all(&logout_dir).unwrap();
    std::fs::write(logout_dir.join("auth.json"), r#"{"google":{"apiKey":"k"}}"#).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&logout_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let out = handle_logout(&logout_dir, &json!({ "providerId": "google" }));
        std::fs::set_permissions(&logout_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(out["ok"], false);
        assert_eq!(out["code"], "io_error");
    }

    let sub_err = handle_subscription_save(
        &temp_dir,
        &json!({ "providerId": "google", "models": [] }),
    );
    assert_eq!(sub_err["ok"], false);
    assert_eq!(sub_err["code"], "io_error");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn reg_err_browse_and_files_report_missing_non_dir_fifo_and_name_taken() {
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_dir = std::env::temp_dir().join(format!("oopbot_bf_err_{}_{}", epoch_ms(), seq));
    let ws = temp_dir.join("ws");
    std::fs::create_dir_all(ws.join("existing_dir")).unwrap();
    std::fs::write(ws.join("regular.txt"), "hello").unwrap();

    // 1. Browse loop: relative path -> browse_path_not_absolute; file path -> not_a_folder; missing -> browse_folder_missing
    let browse_reqs = format!(
        "{{\"type\":\"oopbot_list\",\"id\":1,\"path\":\"relative/dir\"}}\n\
         {{\"type\":\"oopbot_list\",\"id\":2,\"path\":\"{}\"}}\n\
         {{\"type\":\"oopbot_list\",\"id\":3,\"path\":\"{}\"}}\n",
        ws.join("regular.txt").to_string_lossy(),
        ws.join("no_such_dir").to_string_lossy(),
    );
    let mut browse_out = Vec::new();
    run_browse_loop(
        &temp_dir.to_string_lossy(),
        Cursor::new(browse_reqs.into_bytes()),
        &mut browse_out,
    )
    .unwrap();
    let browse_lines: Vec<Value> = String::from_utf8_lossy(&browse_out)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .collect();
    let b1 = browse_lines.iter().find(|v| v["id"] == 1).unwrap();
    assert_eq!(b1["errorI18n"]["key"], "browse_path_not_absolute");
    let b2 = browse_lines.iter().find(|v| v["id"] == 2).unwrap();
    assert_eq!(b2["errorI18n"]["key"], "not_a_folder");
    let b3 = browse_lines.iter().find(|v| v["id"] == 3).unwrap();
    assert_eq!(b3["errorI18n"]["key"], "browse_folder_missing");

    // 2. Files loop: FIFO non-regular rejection, list on missing/file, mkdir duplicate -> files_name_taken
    #[cfg(unix)]
    {
        let fifo = ws.join("pipe.fifo");
        let status = std::process::Command::new("mkfifo").arg(&fifo).status();
        if let Ok(st) = status {
            if st.success() {
                let req = format!(
                    "{{\"type\":\"oopbot_files_read\",\"id\":20,\"root\":\"{}\",\"path\":\"pipe.fifo\"}}\n",
                    ws.to_string_lossy()
                );
                let mut out = Vec::new();
                run_files_loop(&ws.to_string_lossy(), Cursor::new(req.into_bytes()), &mut out).unwrap();
                let msgs: Vec<Value> = String::from_utf8_lossy(&out)
                    .lines()
                    .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                    .collect();
                let r = msgs.iter().find(|v| v["id"] == 20).unwrap();
                assert_eq!(r["errorCode"], "files_not_regular");
                assert_eq!(r["errorI18n"]["key"], "files_not_regular");
            }
        }
    }

    // Unreadable file -> files_no_access (never fake kind: "binary")
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let secret = ws.join("locked.txt");
        std::fs::write(&secret, "cant-read-me").unwrap();
        std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o000)).unwrap();
        let ws_s = ws.to_string_lossy();
        let reqs = format!(
            "{{\"type\":\"oopbot_files_list\",\"id\":30,\"root\":\"{}\",\"path\":\"regular.txt\"}}\n\
             {{\"type\":\"oopbot_files_read\",\"id\":31,\"root\":\"{}\",\"path\":\"missing.txt\"}}\n\
             {{\"type\":\"oopbot_files_read\",\"id\":32,\"root\":\"{}\",\"path\":\"locked.txt\"}}\n\
             {{\"type\":\"oopbot_files_mkdir\",\"id\":33,\"root\":\"{}\",\"path\":\".\",\"name\":\"existing_dir\"}}\n",
            ws_s, ws_s, ws_s, ws_s
        );
        let mut out = Vec::new();
        run_files_loop(&ws_s, Cursor::new(reqs.into_bytes()), &mut out).unwrap();
        std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o644)).unwrap();

        let msgs: Vec<Value> = String::from_utf8_lossy(&out)
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .collect();
        let f30 = msgs.iter().find(|v| v["id"] == 30).unwrap();
        assert_eq!(f30["errorCode"], "not_a_folder");
        assert!(f30["error"].as_str().is_some());

        let f31 = msgs.iter().find(|v| v["id"] == 31).unwrap();
        assert_eq!(f31["errorCode"], "files_gone");

        let f32 = msgs.iter().find(|v| v["id"] == 32).unwrap();
        assert_eq!(f32["errorCode"], "files_no_access");
        assert!(f32.get("kind").is_none());

        let f33 = msgs.iter().find(|v| v["id"] == 33).unwrap();
        assert_eq!(f33["errorCode"], "files_name_taken");
        assert_eq!(f33["errorI18n"]["key"], "files_name_taken");
        assert_eq!(f33["errorI18n"]["args"]["name"], "existing_dir");
    }

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn ensure_aria2c_discovery_loopback_bypass_and_download_cleanup() {
    assert!(is_loopback_url("http://127.0.0.1:8080/oopbot"));
    assert!(is_loopback_url("http://localhost:3000/bin"));
    assert!(is_loopback_url("https://[::1]:8443/bin"));
    assert!(!is_loopback_url("https://github.com/Ahmadfauzi34/OOPBoT/releases/latest/download/oopbot-aarch64-linux-android"));

    let found_prefix = find_aria2c_bin_with(
        Some("/data/data/com.termux/files/usr"),
        Some("/usr/bin"),
        |p| p == std::path::Path::new("/data/data/com.termux/files/usr/bin/aria2c"),
    );
    assert_eq!(
        found_prefix.as_deref(),
        Some(std::path::Path::new("/data/data/com.termux/files/usr/bin/aria2c"))
    );
    let found_path = find_aria2c_bin_with(None, Some("/custom/net/bin:/bin"), |p| {
        p == std::path::Path::new("/custom/net/bin/aria2c")
    });
    assert_eq!(
        found_path.as_deref(),
        Some(std::path::Path::new("/custom/net/bin/aria2c"))
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let temp_dir = std::env::temp_dir().join(format!("oopbot_aria2_{}_{}", epoch_ms(), seq));
        std::fs::create_dir_all(&temp_dir).unwrap();

        let fake_aria = temp_dir.join("fake-aria2c");
        let args_log = temp_dir.join("args.log");
        let script = format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$@\" > \"{}\"\n\
             dir=\"\"; out=\"\"\n\
             while [ $# -gt 0 ]; do\n\
               case \"$1\" in\n\
                 -d) dir=$2; shift 2;;\n\
                 -o) out=$2; shift 2;;\n\
                 --) shift; break;;\n\
                 *) shift;;\n\
               esac\n\
             done\n\
             printf 'ARIA2_OK_BINARY' > \"$dir/$out\"\n\
             printf 'ctrl' > \"$dir/$out.aria2\"\n",
            args_log.display()
        );
        std::fs::write(&fake_aria, script).unwrap();
        std::fs::set_permissions(&fake_aria, std::fs::Permissions::from_mode(0o755)).unwrap();

        let url = "https://github.com/Ahmadfauzi34/OOPBoT/releases/download/v0.5.13/oopbot-aarch64-linux-android";
        let got = download_via_aria2c_at(&fake_aria, url, &temp_dir, "stage.bin")
            .await
            .expect("fake aria2c should return payload");
        assert_eq!(got, b"ARIA2_OK_BINARY");
        assert!(!temp_dir.join("stage.bin").exists());
        assert!(!temp_dir.join("stage.bin.aria2").exists());

        let logged = std::fs::read_to_string(&args_log).unwrap();
        assert!(logged.contains("-x\n8\n-s\n8\n-k\n1M"));
        assert!(logged.contains(url));

        let fail_aria = temp_dir.join("fail-aria2c");
        std::fs::write(
            &fail_aria,
            "#!/bin/sh\nprintf 'partial' > \"$1/fail.bin\" 2>/dev/null || true\nexit 2\n",
        )
        .unwrap();
        std::fs::set_permissions(&fail_aria, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(download_via_aria2c_at(&fail_aria, url, &temp_dir, "fail.bin").await.is_none());

        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn gate_host_engine_install_downloads_extracts_verifies_and_rolls_back_on_corrupt_archive() {
    use std::os::unix::fs::PermissionsExt;

    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_dir = std::env::temp_dir().join(format!("oopbot_eng_inst_{}_{}", epoch_ms(), seq));
    let config_dir = temp_dir.join("config");
    let prefix_dir = temp_dir.join("prefix");
    let home_dir = temp_dir.join("home");
    let pkg_src = temp_dir.join("pkg_src");
    std::fs::create_dir_all(pkg_src.join("bin")).unwrap();
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::create_dir_all(&prefix_dir).unwrap();
    std::fs::create_dir_all(&home_dir).unwrap();

    // 1. Buat fake binary `bin/agy` dan kemas menjadi `.tar.gz`
    let agy_src = pkg_src.join("bin/agy");
    std::fs::write(&agy_src, "#!/bin/sh\necho \"agy 1.5.12\"\n").unwrap();
    std::fs::set_permissions(&agy_src, std::fs::Permissions::from_mode(0o755)).unwrap();

    let tarball_path = temp_dir.join("antigravity-termux-standalone.tar.gz");
    let tar_status = std::process::Command::new("tar")
        .args([
            "-czf",
            tarball_path.to_str().unwrap(),
            "-C",
            pkg_src.to_str().unwrap(),
            "bin/agy",
        ])
        .status()
        .expect("tar -czf should succeed");
    assert!(tar_status.success());
    let tarball_bytes = std::fs::read(&tarball_path).unwrap();

    // 2. Sajikan tarball valid + tarball korup via mock HTTP server lokal
    let (base_url, hits, server) = spawn_mock_release_server(
        vec![
            (
                "/good/antigravity.tar.gz".to_string(),
                200,
                tarball_bytes,
            ),
            (
                "/corrupt/antigravity.tar.gz".to_string(),
                200,
                b"not-a-valid-gzip-archive".to_vec(),
            ),
        ],
        2,
    );

    let spec = crate::config::find_builtin_external_engine("antigravity").unwrap();
    let mut progress_steps = Vec::new();
    let manifest = install_engine_archive(
        &config_dir,
        spec,
        &format!("{}/good/antigravity.tar.gz", base_url),
        "1.5.12",
        true,
        |step, _line| progress_steps.push(step.to_string()),
    )
    .await
    .expect("valid archive install should succeed");

    assert_eq!(manifest.id, "antigravity");
    assert_eq!(manifest.installed_version, "1.5.12");
    assert!(Path::new(&manifest.command).is_file());
    assert!(!manifest.sha256.as_deref().unwrap_or_default().is_empty());
    assert!(progress_steps.iter().any(|s| s == "download"));
    assert!(progress_steps.iter().any(|s| s == "extract"));
    assert!(progress_steps.iter().any(|s| s == "verify"));

    // 3. Cek `handle_engine_list` sebelum & sesudah glibc ada
    let list_before_glibc = handle_engine_list(&config_dir, &prefix_dir, home_dir.to_str().unwrap());
    assert_eq!(list_before_glibc["ok"], true);
    let agy_entry = list_before_glibc["data"]["engines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == "antigravity")
        .unwrap();
    assert_eq!(agy_entry["installed"], true);
    assert_eq!(agy_entry["installedVersion"], "1.5.12");
    assert_eq!(agy_entry["glibcReady"], false);

    // Simulasikan Termux glibc loader tersedia
    let ld_path = prefix_dir.join("glibc/lib/ld-linux-aarch64.so.1");
    std::fs::create_dir_all(ld_path.parent().unwrap()).unwrap();
    std::fs::write(&ld_path, b"elf").unwrap();
    assert!(is_termux_glibc_ready(&prefix_dir));

    let list_after_glibc = handle_engine_list(&config_dir, &prefix_dir, home_dir.to_str().unwrap());
    let agy_entry_glibc = list_after_glibc["data"]["engines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == "antigravity")
        .unwrap();
    assert_eq!(agy_entry_glibc["glibcReady"], true);

    // 4. Instalasi archive korup harus gagal TANPA merusak instalasi v1.5.12 yang sudah ada
    let bad_res = install_engine_archive(
        &config_dir,
        spec,
        &format!("{}/corrupt/antigravity.tar.gz", base_url),
        "1.5.99",
        true,
        |_, _| {},
    )
    .await;
    assert!(bad_res.is_err());

    server.join().unwrap();
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 2);

    // Pastikan manifest & binary lama tetap utuh
    let still_ok = crate::config::load_engine_manifest(&config_dir, "antigravity").unwrap();
    assert_eq!(still_ok.installed_version, "1.5.12");
    assert!(Path::new(&still_ok.command).is_file());

    // 5. Uninstall bersih
    let uninst = handle_engine_uninstall(&config_dir, &json!({ "engineId": "acp:antigravity" }));
    assert_eq!(uninst["ok"], true);
    assert!(crate::config::load_engine_manifest(&config_dir, "antigravity").is_none());
    assert!(!crate::config::engine_dir(&config_dir, "antigravity").exists());

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn gate_host_detect_session_engine_reads_acp_header() {
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_dir = std::env::temp_dir().join(format!("oopbot_eng_sess_{}_{}", epoch_ms(), seq));
    std::fs::create_dir_all(&temp_dir).unwrap();

    let acp_session = temp_dir.join("acp.jsonl");
    std::fs::write(
        &acp_session,
        "{\"type\":\"session\",\"version\":3,\"id\":\"s1\",\"engine\":\"acp:antigravity\"}\n",
    )
    .unwrap();
    assert_eq!(
        detect_session_engine(&acp_session).as_deref(),
        Some("acp:antigravity")
    );

    let native_session = temp_dir.join("native.jsonl");
    std::fs::write(
        &native_session,
        "{\"type\":\"session\",\"version\":3,\"id\":\"s2\"}\n",
    )
    .unwrap();
    assert_eq!(detect_session_engine(&native_session), None);

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[cfg(unix)]
#[tokio::test]
async fn gate_host_engine_install_supports_flat_twin_binary_archive_and_termux_prereqs() {
    use std::os::unix::fs::PermissionsExt;

    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_dir = std::env::temp_dir().join(format!("oopbot_eng_flat_{}_{}", epoch_ms(), seq));
    let config_dir = temp_dir.join("config");
    let prefix_dir = temp_dir.join("prefix");
    let pkg_src = temp_dir.join("pkg_src");
    std::fs::create_dir_all(&pkg_src).unwrap();
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::create_dir_all(prefix_dir.join("bin")).unwrap();

    // 1. Uji deteksi prasyarat Termux (`glibc-repo`, `glibc`, `resolv-conf`, `ca-certificates`)
    let spec = crate::config::find_builtin_external_engine("antigravity").unwrap();
    let missing_all = missing_termux_engine_prereqs(&prefix_dir, spec);
    assert_eq!(
        missing_all,
        vec!["glibc-repo", "glibc", "resolv-conf", "ca-certificates"]
    );
    assert_eq!(
        build_termux_prereq_command(&missing_all),
        "pkg install -y glibc-repo && pkg install -y glibc resolv-conf ca-certificates"
    );

    let ld_path = prefix_dir.join("glibc/lib/ld-linux-aarch64.so.1");
    std::fs::create_dir_all(ld_path.parent().unwrap()).unwrap();
    std::fs::write(&ld_path, b"elf").unwrap();
    std::fs::create_dir_all(prefix_dir.join("etc/tls")).unwrap();
    std::fs::write(prefix_dir.join("etc/resolv.conf"), b"nameserver 8.8.8.8\n").unwrap();
    std::fs::write(prefix_dir.join("etc/tls/cert.pem"), b"cert").unwrap();
    let missing_after = missing_termux_engine_prereqs(&prefix_dir, spec);
    assert!(
        !missing_after.contains(&"glibc")
            && !missing_after.contains(&"resolv-conf")
            && !missing_after.contains(&"ca-certificates")
    );

    // 2. Uji arsip nyata antigravity-termux-standalone.tar.gz: `agy` + `agy.va39` di root tarball
    let agy_src = pkg_src.join("agy");
    let va39_src = pkg_src.join("agy.va39");
    std::fs::write(&va39_src, b"#!/bin/sh\necho \"1.5.12\"\n").unwrap();
    std::fs::set_permissions(&va39_src, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::write(
        &agy_src,
        "#!/bin/sh\ndir=$(dirname \"$0\")\n[ -x \"$dir/agy.va39\" ] || exit 9\n\"$dir/agy.va39\" \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&agy_src, std::fs::Permissions::from_mode(0o755)).unwrap();

    let tarball_path = temp_dir.join("antigravity-termux-standalone.tar.gz");
    let tar_status = std::process::Command::new("tar")
        .args([
            "-czf",
            tarball_path.to_str().unwrap(),
            "-C",
            pkg_src.to_str().unwrap(),
            "agy",
            "agy.va39",
        ])
        .status()
        .expect("tar -czf flat should succeed");
    assert!(tar_status.success());
    let tarball_bytes = std::fs::read(&tarball_path).unwrap();

    let (base_url, hits, server) = spawn_mock_release_server(
        vec![("/flat/antigravity-termux-standalone.tar.gz".to_string(), 200, tarball_bytes)],
        1,
    );

    let manifest = install_engine_archive_with_prefix(
        &config_dir,
        Some(&prefix_dir),
        spec,
        &format!("{}/flat/antigravity-termux-standalone.tar.gz", base_url),
        "1.5.12",
        true,
        |_, _| {},
    )
    .await
    .expect("flat twin-binary archive install should succeed");

    server.join().unwrap();
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(manifest.installed_version, "1.5.12");
    assert!(Path::new(&manifest.command).is_file());
    assert!(
        Path::new(&manifest.command)
            .parent()
            .unwrap()
            .join("agy.va39")
            .is_file(),
        "twin binary agy.va39 harus ikut terpindah di samping agy"
    );

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[cfg(unix)]
#[tokio::test]
async fn gate_host_engine_login_emits_auth_url_and_manual_code_prompt_and_marks_authenticated() {
    use std::io::{BufRead, BufReader, BufWriter, Write};
    use std::net::TcpStream;
    use std::os::unix::fs::PermissionsExt;

    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_dir = std::env::temp_dir().join(format!("oopbot_eng_login_{}_{}", epoch_ms(), seq));
    let config_dir = temp_dir.join("config");
    let prefix_dir = temp_dir.join("prefix");
    let home_dir = temp_dir.join("home");
    let engine_dir = crate::config::engine_dir(&config_dir, "antigravity");
    std::fs::create_dir_all(&engine_dir).unwrap();
    std::fs::create_dir_all(&prefix_dir).unwrap();
    std::fs::create_dir_all(&home_dir).unwrap();

    let fake_bin = engine_dir.join("agy");
    std::fs::write(
        &fake_bin,
        "#!/bin/sh\necho 'Open browser: https://antigravity.google/oauth/mock'\nprintf 'Enter authorization code: '\nIFS= read -r code\n[ \"$code\" = '4/0AUn6MockCode' ] || exit 3\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

    let manifest = crate::config::ExternalEngineManifest {
        id: "antigravity".to_string(),
        protocol: crate::config::ExternalEngineProtocol::Acp,
        display_name: "Antigravity".to_string(),
        source_repo: "wallentx/antigravity-cli-termux".to_string(),
        installed_version: "1.5.12".to_string(),
        command: fake_bin.to_string_lossy().to_string(),
        args: vec!["acp".to_string()],
        installed_at: "2026-11-19T00:00:00Z".to_string(),
        sha256: Some("abc".to_string()),
        authenticated: None,
        default_model: None,
        default_thinking_level: None,
    };
    crate::config::save_engine_manifest(&config_dir, &manifest).unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let cfg_clone = config_dir.clone();
    let pref_clone = prefix_dir.clone();
    let server_handle = tokio::spawn(async move {
        let (tokio_stream, _) = listener.accept().await.unwrap();
        let stream = tokio_stream.into_std().unwrap();
        stream.set_nonblocking(false).unwrap();
        let write_stream = stream.try_clone().unwrap();
        handle_engine_login_mode(
            json!({ "engineId": "antigravity", "loginArgs": ["acp", "--login"] }),
            &cfg_clone,
            &pref_clone,
            BufReader::new(stream),
            BufWriter::new(write_stream),
        )
        .await
        .unwrap();
    });

    let client_task = tokio::task::spawn_blocking(move || {
        let client = TcpStream::connect(addr).unwrap();
        client
            .set_read_timeout(Some(std::time::Duration::from_secs(10)))
            .unwrap();
        let mut client_writer = BufWriter::new(client.try_clone().unwrap());
        let mut client_reader = BufReader::new(client);

        let mut saw_url = false;
        let mut saw_prompt = false;
        let mut saw_ok = false;
        let mut line = String::new();
        while client_reader.read_line(&mut line).unwrap() > 0 {
            let msg: Value = serde_json::from_str(line.trim()).unwrap();
            match msg["type"].as_str() {
                Some("oopbot_auth_url") => {
                    assert_eq!(msg["url"], "https://antigravity.google/oauth/mock");
                    saw_url = true;
                }
                Some("oopbot_auth_prompt") => {
                    assert_eq!(msg["prompt"]["type"], "manual_code");
                    saw_prompt = true;
                    let reply = json!({
                        "type": "oopbot_auth_response",
                        "id": msg["id"],
                        "value": "4/0AUn6MockCode"
                    });
                    writeln!(client_writer, "{}", serde_json::to_string(&reply).unwrap()).unwrap();
                    client_writer.flush().unwrap();
                }
                Some("oopbot_result") => {
                    assert_eq!(msg["ok"], true);
                    assert_eq!(msg["data"]["authenticated"], true);
                    saw_ok = true;
                    break;
                }
                _ => {}
            }
            line.clear();
        }
        (saw_url, saw_prompt, saw_ok)
    });

    let (saw_url, saw_prompt, saw_ok) =
        tokio::time::timeout(std::time::Duration::from_secs(15), client_task)
            .await
            .expect("client timed out")
            .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), server_handle)
        .await
        .expect("server timed out")
        .unwrap();
    assert!(saw_url && saw_prompt && saw_ok);

    let list_after = handle_engine_list(&config_dir, &prefix_dir, home_dir.to_str().unwrap());
    let agy_entry = list_after["data"]["engines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == "antigravity")
        .unwrap();
    assert_eq!(agy_entry["authenticated"], true);

    let _ = std::fs::remove_dir_all(&temp_dir);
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
    let b64 = |bytes: &[u8]| super::browse_files::encode_base64(bytes);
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
         {{\"type\":\"oopbot_files_upload_chunk\",\"id\":12,\"rootKind\":\"home\",\"path\":\".\",\"name\":\"empty.bin\",\"uploadId\":\"u6\",\"offset\":0,\"content\":\"\",\"final\":true}}\n",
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
    let mut downloaded = super::browse_files::decode_base64(by_id(1)["content"].as_str().unwrap()).unwrap();
    assert_eq!(by_id(1)["eof"], false);
    assert_eq!(by_id(1)["size"], payload.len() as u64);
    downloaded.extend(super::browse_files::decode_base64(by_id(2)["content"].as_str().unwrap()).unwrap());
    assert_eq!(by_id(2)["eof"], true);
    assert_eq!(super::git::sha256_hex(&downloaded), super::git::sha256_hex(&payload));
    assert_eq!(by_id(3)["errorCode"], "outside_workspace");
    assert_eq!(by_id(4)["errorCode"], "files_not_regular");
    // Upload roundtrip lands whole, no temp left behind.
    assert_eq!(by_id(5)["received"], 524288);
    assert_eq!(by_id(6)["done"], true);
    assert_eq!(by_id(6)["path"], "sub/up.bin");
    assert_eq!(
        super::git::sha256_hex(&std::fs::read(home.join("sub/up.bin")).unwrap()),
        super::git::sha256_hex(&payload)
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
    let capped = super::files_ops::search_with_limits(
        &req,
        &home_str,
        super::files_ops::SearchLimits {
            results: 3,
            visits: 20_000,
            budget: std::time::Duration::from_secs(5),
        },
    )
    .unwrap();
    assert_eq!(capped["results"].as_array().unwrap().len(), 3);
    assert_eq!(capped["truncated"], true);
    let starved = super::files_ops::search_with_limits(
        &req,
        &home_str,
        super::files_ops::SearchLimits {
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
    let flat = super::files_ops::search_with_limits(
        &req,
        &home_str,
        super::files_ops::SearchLimits {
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
