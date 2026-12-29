use super::*;
#[allow(unused_imports)]
use crate::agent::{AgentEvent, Approver, EventSink, StepsOutcome, ToolStatus};
#[allow(unused_imports)]
use crate::common::fs::read_json_file;
#[allow(unused_imports)]
use crate::common::time::{epoch_ms, iso_now, parse_iso_to_epoch_ms};
#[allow(unused_imports)]
use crate::config::{ModelCatalog, ModelInfo};
#[allow(unused_imports)]
use crate::tools::ToolRegistry;
#[allow(unused_imports)]
use serde_json::{json, Value};
#[allow(unused_imports)]
use std::io::{self, Cursor};
#[allow(unused_imports)]
use std::path::Path;
#[allow(unused_imports)]
use std::sync::atomic::{AtomicU64, Ordering};
#[allow(unused_imports)]
use std::sync::{Arc, Mutex};

#[test]
fn load_providers_applies_model_overrides_and_local_providers() {
    let tmp = std::env::temp_dir().join(format!("oopbot_rpc_test_{}", epoch_ms()));
    let _ = std::fs::create_dir_all(&tmp);
    std::fs::write(
        tmp.join("models.json"),
        serde_json::to_string_pretty(&json!({
            "providers": {
                "google": {
                    "modelOverrides": {
                        "gemini-2.5-flash": {
                            "name": "Flash Override Dari Aplikasi",
                            "maxTokens": 8192,
                            "reasoning": false
                        }
                    }
                },
                "oopbot-local": {
                    "baseUrl": "http://127.0.0.1:8080/v1",
                    "api": "openai-completions",
                    "apiKey": "no-api-key",
                    "models": [
                        {
                            "id": "qwen3-4b",
                            "name": "Qwen3 4B Local",
                            "reasoning": true,
                            "contextWindow": 32768,
                            "maxTokens": 4096
                        }
                    ]
                }
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let cat = ModelCatalog::builtin();
    let providers = load_providers(&tmp, &cat);
    let google = providers.get("google").unwrap();
    let flash = google
        .models
        .iter()
        .find(|m| m.id == "gemini-2.5-flash")
        .unwrap();
    assert_eq!(flash.label, "Flash Override Dari Aplikasi");
    assert_eq!(flash.output_token_limit, Some(8192));
    assert!(!flash.reasoning);

    let local = providers.get("oopbot-local").unwrap();
    assert!(local.has_auth);
    assert_eq!(local.models.len(), 1);
    assert_eq!(local.models[0].id, "qwen3-4b");
    assert_eq!(local.models[0].input_token_limit, Some(32768));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn load_providers_uses_scanned_models_without_mixing_hardcoded_models() {
    let tmp = std::env::temp_dir().join(format!("oopbot_scan_test_{}", epoch_ms()));
    let _ = std::fs::create_dir_all(&tmp);

    // Simulasikan hasil scan live dari token pengguna yang hanya mendukung gemini-2.0-flash
    let scanned = vec![ModelInfo {
        id: "gemini-2.0-flash".to_string(),
        label: "Gemini 2.0 Flash (Scanned)".to_string(),
        provider: "google".to_string(),
        supports_tools: true,
        input_token_limit: Some(1_048_576),
        output_token_limit: Some(8192),
        description: "Scanned from token".to_string(),
        api: "google-generative-ai".to_string(),
        reasoning: true,
        thinking_level_map: None,
        input: vec!["text".to_string(), "image".to_string()],
        cost: None,
    }];

    save_scanned_models_to_config(&tmp, "google", &scanned, "test-api-key").unwrap();

    let cat = ModelCatalog::builtin();
    let providers = load_providers(&tmp, &cat);
    let google = providers.get("google").unwrap();

    // Harus HANYA berisi model hasil scan dari token, TIDAK mencampur model hardcode bawaan!
    assert_eq!(google.models.len(), 1);
    assert_eq!(google.models[0].id, "gemini-2.0-flash");
    assert!(!google
        .models
        .iter()
        .any(|m| m.id == "gemini-3.5-flash-lite"));

    // Verifikasi sidik kunci scan tersimpan, kuncinya sendiri tidak
    let read_back = read_json_file(&tmp.join("system/models.json"));
    assert!(read_back["providers"]["google"]["scannedKeyFingerprint"].is_null());
    let auth_back = read_json_file(&tmp.join("system/auth.json"));
    assert_eq!(
        auth_back["google"]["scannedKeyFingerprint"].as_str(),
        Some(crate::config::store::key_fingerprint("test-api-key").as_str())
    );
    assert!(read_back["providers"]["google"]["scannedApiKey"].is_null());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn credential_stage1_rpc_auth_wins_over_legacy_models_key() {
    let tmp = TempConfigGuard::new("cred_rpc_auth_wins");
    std::fs::create_dir_all(tmp.path().join("system")).unwrap();
    std::fs::write(
        tmp.path().join("system/auth.json"),
        json!({ "custom": { "type": "api_key", "apiKey": "rotated-secret" } }).to_string(),
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("system/models.json"),
        json!({
            "providers": {
                "custom": {
                    "baseUrl": "https://example.test/v1",
                    "api": "openai-completions",
                    "apiKey": "revoked-legacy-secret",
                    "models": [{ "id": "m1", "name": "M1" }]
                },
                "legacy-only": {
                    "baseUrl": "https://example.test/v1",
                    "api": "openai-completions",
                    "apiKey": "legacy-only-secret",
                    "models": [{ "id": "m2", "name": "M2" }]
                }
            }
        })
        .to_string(),
    )
    .unwrap();
    let providers = load_providers(tmp.path(), &ModelCatalog::builtin());
    assert_eq!(providers["custom"].api_key, "rotated-secret");
    assert!(providers["custom"].has_auth);
    // Legacy-only remains a read fallback until startup cleanup migrates it.
    assert_eq!(providers["legacy-only"].api_key, "legacy-only-secret");
}

#[test]
fn reg005_available_models_empty_scope_and_no_local_duplicate() {
    let tmp = TempConfigGuard::new("reg005_models_scope");
    std::fs::write(
        tmp.path().join("settings.json"),
        json!({ "enabledModels": [] }).to_string(),
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("models.json"),
        json!({
            "providers": {
                "oopbot-local": {
                    "baseUrl": "http://127.0.0.1:11434/v1",
                    "api": "openai-completions",
                    "models": [{ "id": "llama3.2", "name": "Llama 3.2" }]
                }
            }
        })
        .to_string(),
    )
    .unwrap();

    let server = RpcServer::new_in_dir_with_cwd(
        tmp.path().to_path_buf(),
        tmp.path().to_path_buf(),
        None,
        None,
        vec![],
    )
    .unwrap();
    let models = server.available_models_json();
    let local_matches: Vec<&Value> = models
        .iter()
        .filter(|m| m["id"] == "llama3.2" && m["provider"] == "oopbot-local")
        .collect();
    assert_eq!(
        local_matches.len(),
        1,
        "empty enabledModels must leave scope unrestricted and local model must appear once"
    );
}


#[test]
fn no_credentials_state_claims_no_model_connected_provider_unchanged() {
    // No credentials anywhere: state must not claim the catalog default.
    let bare = TempConfigGuard::new("neutral_label_bare");
    let server = RpcServer::new_in_dir_with_cwd(
        bare.path().to_path_buf(),
        bare.path().to_path_buf(),
        None,
        None,
        vec![],
    )
    .unwrap();
    assert!(server.state_json()["model"].is_null());
    assert!(server.current_model_json().is_null());
    assert!(
        server.available_models_json().is_empty(),
        "without credentials the picker must offer no catalog models"
    );

    // A connected (keyless local) provider keeps reporting its model.
    let connected = TempConfigGuard::new("neutral_label_connected");
    std::fs::write(
        connected.path().join("models.json"),
        json!({
            "providers": {
                "oopbot-local": {
                    "baseUrl": "http://127.0.0.1:11434/v1",
                    "api": "openai-completions",
                    "models": [{ "id": "llama3.2", "name": "Llama 3.2" }]
                }
            }
        })
        .to_string(),
    )
    .unwrap();
    let server = RpcServer::new_in_dir_with_cwd(
        connected.path().to_path_buf(),
        connected.path().to_path_buf(),
        None,
        None,
        vec![],
    )
    .unwrap();
    assert_eq!(server.state_json()["model"]["id"], "llama3.2");
    assert_eq!(server.current_model_json()["id"], "llama3.2");
    let offered = server.available_models_json();
    assert_eq!(offered.len(), 1);
    assert_eq!(offered[0]["provider"], "oopbot-local");
}

#[tokio::test]
async fn reg_err_transient_llm_error_covers_network_and_529_without_matching_4xx() {
    for transient in [
        "HTTP 529 overloaded",
        "429 Too Many Requests",
        "Service Temporarily Unavailable",
        "connection reset by peer",
        "connection closed before message completed",
        "broken pipe",
        "request timeout after 30s",
        "error sending request for url",
        "empty response from provider",
    ] {
        assert!(
            crate::common::retry::classify_provider_error(transient).is_retryable(),
            "expected transient match for: {}",
            transient
        );
    }

    for fatal in [
        "HTTP 400 Bad Request: invalid field",
        "HTTP 401 Unauthorized: invalid api key",
        "HTTP 403 Forbidden: billing disabled",
        "HTTP 404 Not Found: model does not exist",
    ] {
        assert!(
            !crate::common::retry::classify_provider_error(fatal).is_retryable(),
            "did not expect transient match for: {}",
            fatal
        );
    }
}

#[tokio::test]
async fn reg_err_rpc_config_write_failure_is_returned_and_reported_by_slash_command() {
    let blocked = TempConfigGuard::new("rpc_write_blocked");
    std::fs::create_dir_all(blocked.path().join("system/settings.json")).unwrap();
    std::fs::create_dir_all(blocked.path().join("system/models.json")).unwrap();
    std::fs::create_dir_all(blocked.path().join("system/auth.json")).unwrap();

    assert!(save_settings_fields(blocked.path(), Some("google"), Some("gemini-2.5-flash"), None).is_err());
    assert!(save_model_override_to_config(
        blocked.path(),
        "google",
        "gemini-2.5-flash",
        &json!({ "maxTokens": 4096 })
    )
    .is_err());
    assert!(save_auth_key(blocked.path(), "google", "k", None).is_err());

    let tmp = TempConfigGuard::new("rpc_slash_save_err");
    let server = RpcServer::new_in_dir_with_cwd(
        tmp.path().to_path_buf(),
        tmp.path().to_path_buf(),
        None,
        None,
        vec![],
    )
    .unwrap();
    let models_path = tmp.path().join("system/models.json");
    if models_path.exists() {
        let _ = std::fs::remove_file(&models_path);
    }
    std::fs::create_dir_all(&models_path).unwrap();

    let reply = server
        .runtime
        .handle_slash_command("/max-tokens 2048")
        .await
        .unwrap();
    assert!(
        reply.contains("Gagal menyimpan"),
        "expected failure reply when models.json write fails, got: {}",
        reply
    );
    assert!(
        !reply.contains("berhasil disimpan"),
        "must not falsely claim success: {}",
        reply
    );
}

#[tokio::test]
async fn whitespace_model_key_and_unconnected_active_provider_claim_no_model() {
    // M1a: a whitespace-only apiKey in models.json is not a credential.
    let ws = TempConfigGuard::new("neutral_label_whitespace_key");
    std::fs::write(
        ws.path().join("models.json"),
        json!({
            "providers": {
                "custom-ws": {
                    "baseUrl": "https://example.invalid/v1",
                    "api": "openai-completions",
                    "apiKey": "   ",
                    "models": [{ "id": "m1", "name": "M One" }]
                }
            }
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        ws.path().join("settings.json"),
        json!({ "defaultProvider": "custom-ws", "defaultModel": "m1" }).to_string(),
    )
    .unwrap();
    let cat = ModelCatalog::builtin();
    let providers = load_providers(ws.path(), &cat);
    let custom = providers.get("custom-ws").unwrap();
    assert!(!custom.has_auth, "whitespace apiKey must not count as auth");
    assert!(custom.api_key.is_empty());
    let server = RpcServer::new_in_dir_with_cwd(
        ws.path().to_path_buf(),
        ws.path().to_path_buf(),
        None,
        None,
        vec![],
    )
    .unwrap();
    assert!(server.state_json()["model"].is_null());
    assert!(server.current_model_json().is_null());

    // M1b: provider A connected, active switched to provider B without a
    // key — the chip and slash surfaces must go neutral again.
    let ab = TempConfigGuard::new("neutral_label_active_unconnected");
    std::fs::write(
        ab.path().join("models.json"),
        json!({
            "providers": {
                "oopbot-local": {
                    "baseUrl": "http://127.0.0.1:11434/v1",
                    "api": "openai-completions",
                    "models": [{ "id": "llama3.2", "name": "Llama 3.2" }]
                },
                "custom-b": {
                    "baseUrl": "https://example.invalid/v1",
                    "api": "openai-completions",
                    "models": [{ "id": "m-b", "name": "M B" }]
                }
            }
        })
        .to_string(),
    )
    .unwrap();
    let server = RpcServer::new_in_dir_with_cwd(
        ab.path().to_path_buf(),
        ab.path().to_path_buf(),
        None,
        None,
        vec![],
    )
    .unwrap();
    assert_eq!(server.state_json()["model"]["id"], "llama3.2");
    let reply = server
        .runtime
        .handle_slash_command("/model custom-b/m-b")
        .await
        .unwrap();
    assert!(
        reply.contains("belum ada key"),
        "switching to a keyless provider must say so, got: {}",
        reply
    );
    assert!(server.state_json()["model"].is_null());
    assert!(server.current_model_json().is_null());
    let reply = server.runtime.handle_slash_command("/model").await.unwrap();
    assert!(
        reply.contains("Belum ada model terhubung"),
        "expected neutral /model, got: {}",
        reply
    );
    let reply = server
        .runtime
        .handle_slash_command("/models")
        .await
        .unwrap();
    assert!(
        !reply.contains("(aktif)"),
        "no model may be marked active without credentials, got: {}",
        reply
    );
}

#[tokio::test]
async fn slash_surfaces_claim_no_model_without_credentials() {
    // M2: empty config — /model, /models, /provider stay neutral.
    let bare = TempConfigGuard::new("neutral_label_slash_bare");
    let server = RpcServer::new_in_dir_with_cwd(
        bare.path().to_path_buf(),
        bare.path().to_path_buf(),
        None,
        None,
        vec![],
    )
    .unwrap();
    let reply = server.runtime.handle_slash_command("/model").await.unwrap();
    assert!(
        reply.contains("Belum ada model terhubung"),
        "expected neutral /model, got: {}",
        reply
    );
    assert!(!reply.contains("Model aktif saat ini"));
    let reply = server
        .runtime
        .handle_slash_command("/models")
        .await
        .unwrap();
    assert!(
        !reply.contains("(aktif)"),
        "no active mark without credentials, got: {}",
        reply
    );
    assert!(
        reply.contains("Belum ada model terhubung") && !reply.contains("google/"),
        "empty /models must say connect, not list the catalog, got: {}",
        reply
    );
    let reply = server
        .runtime
        .handle_slash_command("/provider")
        .await
        .unwrap();
    assert!(
        !reply.contains("(aktif)"),
        "no active provider mark without credentials, got: {}",
        reply
    );
}
