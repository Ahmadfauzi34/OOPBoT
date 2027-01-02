use super::*;
use crate::common::fs::read_json_file;
use serde_json::json;

#[test]
fn lookup_by_index_and_id() {
    let mut cat = ModelCatalog::builtin();
    assert_eq!(cat.find("1").unwrap().id, "gemini-3.5-flash-lite");
    assert_eq!(cat.find("gemini-2.5-pro").unwrap().label, "Gemini 2.5 Pro");
    cat.set_default_model("gemini-experimental-custom");
    assert_eq!(cat.default_model(), "gemini-experimental-custom");
    assert!(cat.find("gemini-experimental-custom").is_some());
}

#[test]
fn builtin_catalog_plants_no_default_provider_or_model() {
    let catalog = builtin_catalog_json();
    assert!(catalog["defaultProvider"].is_null());
    assert!(catalog["defaultModel"].is_null());
    assert!(!catalog["providers"].as_array().unwrap().is_empty());
}

#[test]
fn builtin_providers_cover_all_six_reference_providers() {
    let providers = builtin_providers();
    let ids: Vec<&str> = providers.iter().map(|p| p.id.as_str()).collect();
    for expected in [
        "google",
        "openrouter",
        "zai",
        "kimi-coding",
        "anthropic",
        "openai-codex",
    ] {
        assert!(ids.contains(&expected), "missing provider {}", expected);
        let p = providers.iter().find(|p| p.id == expected).unwrap();
        assert!(!p.models.is_empty(), "provider {} has no models", expected);
    }
}

#[test]
fn model_overrides_and_thinking_levels_work() {
    let mut m = ModelCatalog::builtin()
        .find("gemini-2.5-flash")
        .unwrap()
        .clone();
    assert!(m.reasoning);
    assert!(m.available_thinking_levels().contains(&"high".to_string()));

    m.apply_override(&json!({
        "name": "Flash Kustom App",
        "contextWindow": 500_000,
        "maxTokens": 16_000,
        "thinkingLevelMap": {
            "minimal": "low",
            "low": "low",
            "medium": "medium",
            "high": null,
            "xhigh": null
        },
        "input": ["text"],
        "cost": { "input": 0.5, "output": 1.5 }
    }));
    assert_eq!(m.label, "Flash Kustom App");
    assert_eq!(m.input_token_limit, Some(500_000));
    assert_eq!(m.output_token_limit, Some(16_000));
    assert_eq!(m.input, vec!["text".to_string()]);
    assert_eq!(
        m.available_thinking_levels(),
        vec!["off", "minimal", "low", "medium"]
    );
    assert_eq!(m.clamp_thinking_level("high"), "medium");
}

#[test]
fn google_thinking_levels_strict_per_model() {
    let catalog = ModelCatalog::builtin();
    let lite = catalog.find("gemini-3.5-flash-lite").unwrap();
    assert_eq!(
        lite.available_thinking_levels(),
        vec!["minimal", "low", "medium", "high"]
    );
    // Off lama ter-clamp ke terendah, bukan medium.
    assert_eq!(lite.clamp_thinking_level("off"), "minimal");
    assert_eq!(lite.clamp_thinking_level("xhigh"), "high");
    let gemma = catalog.find("gemma-4-31b-it").unwrap();
    assert_eq!(gemma.available_thinking_levels(), vec!["off"]);
    assert_eq!(gemma.clamp_thinking_level("high"), "off");
    // reasoning:false tidak menawarkan Off untuk Gemini 3: intersect
    // tabel ketat tetap berlaku, jatuh ke level terendah strict.
    let mut lite_no_reasoning = lite.clone();
    lite_no_reasoning.reasoning = false;
    assert_eq!(
        lite_no_reasoning.available_thinking_levels(),
        vec!["minimal"]
    );
    // Level tak dikenal jatuh ke terendah, bukan medium.
    assert_eq!(lite.clamp_thinking_level("turbo"), "minimal");
}

#[test]
fn catalog_clamp_receipt_every_change_all_cells() {
    let catalog = ModelCatalog::builtin();
    let lite = catalog.find("gemini-3.5-flash-lite").unwrap();
    let gemma = catalog.find("gemma-4-31b-it").unwrap();
    let mut lite_no_reasoning = lite.clone();
    lite_no_reasoning.reasoning = false;
    // (model, diminta, hasil, sebab) — clamp dikenal dan tak dikenal
    // di sel reasoning:true, supported tunggal (Gemma), dan
    // reasoning:false semuanya ber-receipt di titik katalog.
    let cases = [
        (lite, "off", "minimal", "clamp"),
        (lite, "xhigh", "high", "clamp"),
        (lite, "turbo", "minimal", "level-tak-dikenal"),
        (gemma, "high", "off", "clamp"),
        (gemma, "turbo", "off", "level-tak-dikenal"),
        (&lite_no_reasoning, "off", "minimal", "clamp"),
        (&lite_no_reasoning, "high", "minimal", "clamp"),
        (&lite_no_reasoning, "turbo", "minimal", "level-tak-dikenal"),
    ];
    for (model, diminta, hasil, sebab) in cases {
        let (result, receipt) = model.clamp_thinking_level_with_receipt(diminta);
        assert_eq!(result, hasil, "{} {diminta}", model.id);
        assert_eq!(
            receipt.as_deref(),
            Some(
                format!(
                    "guard: thinking model={} diminta={diminta} hasil={hasil} sebab={sebab}",
                    model.id
                )
                .as_str()
            ),
            "{} {diminta}",
            model.id
        );
    }
    // Level sah tanpa perubahan: tanpa receipt di semua sel.
    for (model, level) in [
        (lite, "low"),
        (gemma, "off"),
        (&lite_no_reasoning, "minimal"),
    ] {
        let (result, receipt) = model.clamp_thinking_level_with_receipt(level);
        assert_eq!(result, level);
        assert!(receipt.is_none(), "{} {level}", model.id);
    }
    // Rantai katalog→wire reasoning:false: hasil clamp katalog
    // (minimal) menjadi thinkingConfig minimal di wire, bukan kosong.
    let (clamped, _) = lite_no_reasoning.clamp_thinking_level_with_receipt("off");
    let (cfg, _) = crate::common::thinking::google_thinking_config_with_reasoning_receipt(
        &lite_no_reasoning.id,
        &clamped,
        false,
    );
    assert_eq!(cfg.unwrap()["thinkingLevel"], "minimal");
}

#[test]
fn parses_gemini_and_openai_model_lists_with_capabilities() {
    let gemini_json = json!({
        "models": [
            {
                "name": "models/gemini-2.5-flash",
                "displayName": "Gemini 2.5 Flash",
                "inputTokenLimit": 1048576,
                "outputTokenLimit": 65536,
                "supportedGenerationMethods": ["generateContent", "countTokens"]
            },
            {
                "name": "models/text-embedding-004",
                "supportedGenerationMethods": ["embedContent"]
            }
        ]
    });
    let parsed = parse_models_response(&gemini_json, "google");
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].id, "gemini-2.5-flash");
    assert_eq!(parsed[0].input_token_limit, Some(1_048_576));
    assert!(parsed[0].reasoning);

    let openai_json = json!({
        "object": "list",
        "data": [
            {
                "id": "deepseek-chat",
                "name": "DeepSeek V3",
                "context_length": 64000,
                "reasoning_effort": ["low", "high"],
                "architecture": { "input_modalities": ["text"] },
                "pricing": { "prompt": "0.00000027", "completion": "0.0000011" }
            }
        ]
    });
    let parsed_oa = parse_models_response(&openai_json, "openrouter");
    assert_eq!(parsed_oa.len(), 1);
    assert_eq!(parsed_oa[0].id, "deepseek-chat");
    assert_eq!(parsed_oa[0].label, "DeepSeek V3");
    assert_eq!(parsed_oa[0].input_token_limit, Some(64_000));
    assert!(parsed_oa[0].reasoning);
    assert_eq!(parsed_oa[0].input, vec!["text".to_string()]);
    assert!(parsed_oa[0].thinking_level_map.is_some());
    assert!(parsed_oa[0].cost.is_some());
}

#[test]
fn resolves_model_scope_patterns() {
    let available = vec![
        ModelCatalog::builtin()
            .find("gemini-2.5-flash")
            .unwrap()
            .clone(),
        ModelCatalog::builtin()
            .find("gemini-2.5-pro")
            .unwrap()
            .clone(),
    ];
    let patterns = vec![
        "gemini/gemini-2.5-pro:high".to_string(),
        "*flash*".to_string(),
    ];
    let scoped = resolve_model_scope(&patterns, &available);
    assert_eq!(scoped.len(), 2);
    assert_eq!(scoped[0].0.id, "gemini-2.5-pro");
    assert_eq!(scoped[0].1.as_deref(), Some("high"));
    assert_eq!(scoped[1].0.id, "gemini-2.5-flash");
    assert_eq!(scoped[1].1, None);
}

#[test]
fn reg005_extract_auth_credentials_supports_oauth_and_api_key() {
    let doc = json!({
        "anthropic": { "type": "oauth", "access": "oa-tok-1", "refresh": "ref-1" },
        "openai-codex": { "access_token": "oa-tok-2" },
        "openrouter": { "type": "api_key", "key": "sk-or-123" },
        "google": "AIza-direct-str",
        "zai": { "apiKey": "no-api-key" }
    });
    assert_eq!(
        extract_auth_credentials(&doc, "anthropic"),
        Some(("oa-tok-1".to_string(), "oauth"))
    );
    assert_eq!(
        extract_auth_credentials(&doc, "openai-codex"),
        Some(("oa-tok-2".to_string(), "oauth"))
    );
    assert_eq!(
        extract_auth_credentials(&doc, "openrouter"),
        Some(("sk-or-123".to_string(), "api_key"))
    );
    assert_eq!(
        extract_auth_credentials(&doc, "google"),
        Some(("AIza-direct-str".to_string(), "api_key"))
    );
    assert_eq!(extract_auth_credentials(&doc, "zai"), None);
}

#[test]
fn config_store_roundtrips_auth_settings_and_models_with_secure_permissions() {
    let dir = std::env::temp_dir().join(format!("oopbot_config_store_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // 1. save_auth_key dengan base_url menulis system/auth.json (0o600) + system/models.json
    store::save_auth_key_with_home(
        &dir, None,
        "openrouter",
        "sk-or-test",
        Some("https://openrouter.ai/api/v1"),
    )
    .unwrap();
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(
        extract_auth_credentials(&auth, "openrouter"),
        Some(("sk-or-test".to_string(), "api_key"))
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join("system/auth.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
    let models = read_json_file(&dir.join("system/models.json"));
    assert_eq!(
        models["providers"]["openrouter"]["baseUrl"],
        "https://openrouter.ai/api/v1"
    );

    // 2. remove_auth_key menghapus provider dan menjaga permission 0o600
    store::remove_auth_key_with_home(&dir, None, "openrouter").unwrap();
    let auth_after = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(extract_auth_credentials(&auth_after, "openrouter"), None);

    // 3. save_settings_defaults menyimpan defaultProvider, defaultModel, defaultThinkingLevel
    store::save_settings_defaults(&dir, Some("google"), Some("gemini-2.5-pro"), Some("high"))
        .unwrap();
    let settings = read_json_file(&dir.join("system/settings.json"));
    assert_eq!(settings["defaultProvider"], "google");
    assert_eq!(settings["defaultModel"], "gemini-2.5-pro");
    assert_eq!(settings["defaultThinkingLevel"], "high");

    // 4. save_scanned_models & save_model_override
    let flash = ModelCatalog::builtin()
        .find("gemini-2.5-flash")
        .unwrap()
        .clone();
    store::save_scanned_models(&dir, "google", &[flash], "AIza-test").unwrap();
    store::save_model_override(
        &dir,
        "google",
        "gemini-2.5-flash",
        &json!({ "contextWindow": 512_000 }),
    )
    .unwrap();
    let models_after = read_json_file(&dir.join("system/models.json"));
    assert_eq!(
        models_after["providers"]["google"]["models"][0]["id"],
        "gemini-2.5-flash"
    );
    assert_eq!(
        models_after["providers"]["google"]["modelOverrides"]["gemini-2.5-flash"]["contextWindow"],
        512_000
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn credential_stage1_single_source_0600_and_corrupt_quarantine() {
    let dir = std::env::temp_dir().join(format!(
        "oopbot_cred_stage1_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("system")).unwrap();
    // Legacy duplicate key in models.json + corrupt auth.json.
    std::fs::write(
        dir.join("system/models.json"),
        r#"{"providers":{"google":{"baseUrl":"https://example.test","apiKey":"legacy-secret","scannedApiKey":"legacy-secret"}}}"#,
    )
    .unwrap();
    std::fs::write(dir.join("system/auth.json"), "{corrupt-with-key").unwrap();

    store::save_auth_key_with_home(&dir, None, "google", "fresh-secret", Some("https://example.test")).unwrap();

    // Corrupt auth quarantined byte-identical, new auth has the key.
    let conflicts: Vec<_> = std::fs::read_dir(dir.join("system/conflicts"))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(
        std::fs::read_to_string(conflicts[0].path()).unwrap(),
        "{corrupt-with-key"
    );
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(
        extract_auth_credentials(&auth, "google"),
        Some(("fresh-secret".to_string(), "api_key"))
    );
    // models.json: no raw key anywhere, mode 0600.
    let models_raw = std::fs::read_to_string(dir.join("system/models.json")).unwrap();
    assert!(!models_raw.contains("legacy-secret"), "{}", models_raw);
    assert!(!models_raw.contains("fresh-secret"), "{}", models_raw);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for name in ["auth.json", "models.json"] {
            let mode = std::fs::metadata(dir.join("system").join(name))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "{}", name);
        }
        let qmode = conflicts[0].metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(qmode, 0o600);
    }
    // Scanned models store a fingerprint, never the key.
    let flash = ModelCatalog::builtin()
        .find("gemini-2.5-flash")
        .unwrap()
        .clone();
    store::save_scanned_models(&dir, "google", &[flash], "fresh-secret").unwrap();
    let models_raw = std::fs::read_to_string(dir.join("system/models.json")).unwrap();
    assert!(!models_raw.contains("fresh-secret"), "{}", models_raw);
    let models = read_json_file(&dir.join("system/models.json"));
    assert!(models["providers"]["google"]["scannedKeyFingerprint"].is_null());
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(
        auth["google"]["scannedKeyFingerprint"],
        store::key_fingerprint("fresh-secret")
    );
    assert!(store::scanned_key_matches(&dir, "google", "fresh-secret"));
    assert!(!store::scanned_key_matches(&dir, "google", ""));
    assert!(models["providers"]["google"]["scannedApiKey"].is_null());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn credential_stage1_legacy_only_key_migrates_and_non_utf8_quarantined() {
    let dir = std::env::temp_dir().join(format!(
        "oopbot_cred_legacy_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("system")).unwrap();
    // Legacy-only key: only in models.json, auth.json absent.
    std::fs::write(
        dir.join("system/models.json"),
        r#"{"providers":{"custom":{"baseUrl":"https://example.test","apiKey":"legacy-only-secret"},"google":{"apiKey":"stale-legacy"}}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("system/auth.json"),
        r#"{"google":{"type":"api_key","apiKey":"auth-wins"}}"#,
    )
    .unwrap();

    // Unrelated models write must migrate, not delete, the legacy key.
    store::save_model_override(&dir, "other", "m1", &json!({ "contextWindow": 1 })).unwrap();
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(
        extract_auth_credentials(&auth, "custom"),
        Some(("legacy-only-secret".to_string(), "api_key"))
    );
    // Existing auth entry wins over the stale legacy copy.
    assert_eq!(
        extract_auth_credentials(&auth, "google"),
        Some(("auth-wins".to_string(), "api_key"))
    );
    let models_raw = std::fs::read_to_string(dir.join("system/models.json")).unwrap();
    assert!(!models_raw.contains("legacy-only-secret"), "{}", models_raw);
    assert!(!models_raw.contains("stale-legacy"), "{}", models_raw);

    // Non-UTF-8 corrupt auth is quarantined byte-identical.
    std::fs::write(dir.join("system/auth.json"), [0xff, 0xfe, b'{']).unwrap();
    store::save_auth_key_with_home(&dir, None, "google", "fresh", None).unwrap();
    let conflicts: Vec<_> = std::fs::read_dir(dir.join("system/conflicts"))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(
        std::fs::read(conflicts[0].path()).unwrap(),
        vec![0xff, 0xfe, b'{']
    );
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(
        extract_auth_credentials(&auth, "google"),
        Some(("fresh".to_string(), "api_key"))
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn credential_stage1_strip_pattern_url_and_migration_forms() {
    let mut value = json!({
        "webSearch": {
            "tavilyApiKey": "tavily-secret",
            "braveApiKey": "brave-secret",
            "serperApiKey": "serper-secret",
            "searxngUrl": "https://user:pass@example.test/search?api_key=query-secret&q=hi"
        },
        "api_key": "a",
        "ApiKey": "b",
        "bearer": "c",
        "credentials": { "x": "d" },
        "privateKey": "e",
        "baseUrl": "https://example.test/v1?token=query-secret&x=1",
        "fragUrl": "https://example.test/cb#state=ok;access_token=frag-secret",
        "fragUrl2": "https://example.test/cb#access_token=frag2-secret&state=ok",
        "apiKeys": ["plural-secret"],
        "tokens": ["tokens-secret"],
        "passwd": "passwd-secret",
        "userPasswd": "userpasswd-secret",
        "pwd": "pwd-secret",
        "userPwd": "userpwd-secret",
        "cookie": "cookie-secret",
        "cookies": "cookies-secret",
        "sessionCookie": "sessioncookie-secret",
        "sessionId": "sessionid-secret",
        "session_id": "session-id-secret",
        "secretKey": "secretkey-secret",
        "accessKeyId": "accesskeyid-secret",
        "aws_secret_access_key": "aws-secret",
        "encryptionKey": "encryptionkey-secret",
        "signingKey": "signingkey-secret",
        "sessionKey": "sessionkey-secret",
        "passphrase": "passphrase-secret",
        "monkey": "monkey-keep",
        "keyboard": "keyboard-keep",
        "schemeRelative": "//user2:pass2@example.test/v1?secretKey=scheme-secret&x=1",
        "pctUrl": "https://example.test/v1?api%5Fkey=pct-secret&x=1",
        "keep": "no-api-key",
        "apiKey": "no-api-key"
    });
    store::strip_credential_fields(&mut value);
    let raw = value.to_string();
    for secret in [
        "tavily-secret",
        "brave-secret",
        "serper-secret",
        "query-secret",
        "frag-secret",
        "frag2-secret",
        "plural-secret",
        "tokens-secret",
        "passwd-secret",
        "userpasswd-secret",
        "pwd-secret",
        "userpwd-secret",
        "cookie-secret",
        "cookies-secret",
        "sessioncookie-secret",
        "sessionid-secret",
        "session-id-secret",
        "secretkey-secret",
        "accesskeyid-secret",
        "aws-secret",
        "encryptionkey-secret",
        "signingkey-secret",
        "sessionkey-secret",
        "passphrase-secret",
        "scheme-secret",
        "pct-secret",
        "user2:pass2",
        "user:pass",
    ] {
        assert!(!raw.contains(secret), "{} in {}", secret, raw);
    }
    // Sufiks eksplisit, bukan generik *key.
    assert_eq!(value["monkey"], "monkey-keep");
    assert_eq!(value["keyboard"], "keyboard-keep");
    assert_eq!(value["schemeRelative"], "//example.test/v1?x=1");
    assert_eq!(value["pctUrl"], "https://example.test/v1?x=1");
    assert_eq!(value["fragUrl"], "https://example.test/cb#state=ok");
    assert_eq!(value["fragUrl2"], "https://example.test/cb#state=ok");
    assert_eq!(value["apiKey"], "no-api-key");
    assert_eq!(
        value["webSearch"]["searxngUrl"],
        "https://example.test/search?q=hi"
    );

    let dir = std::env::temp_dir().join(format!(
        "oopbot_cred_forms_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("system")).unwrap();
    std::fs::write(
        dir.join("system/models.json"),
        r#"{"providers":{
            "a":{"auth":{"access":"oauth-legacy"}},
            "b":{"token":"token-legacy"},
            "c":{"scannedApiKey":"scanned-only"},
            "d":{"apiKey":"must-not-overwrite"},
            "e":{"apiKey":"type-only-legacy"},
            "f":{"apiKey":"note-only-legacy"},
            "g":{"apiKey":"wadah-auth-legacy"},
            "h":{"apiKey":"wadah-credentials-legacy"},
            "i":{"apiKey":"must-not-overwrite-nested"},
            "j":{"apiKey":"must-not-overwrite-wadah"},
            "k":{"api_key":"apikey-legacy"},
            "l":{"bearer":"bearer-legacy"},
            "m":{"credentials":{"apiKey":"credentials-legacy"}},
            "n":{"secretKey":"secretkey-legacy"},
            "o":{"mySecretKey":"mysecret-legacy"},
            "p":{"myPassphrase":"mypassphrase-legacy"},
            "q":{"accessKey":"accesskey-legacy"},
            "r":{"credentials":[{"apiKey":"credentials-array-legacy"}]},
            "s":{"credentials":{"deep":{"apiKey":"credentials-deep-legacy"}}},
            "t":{"credentials":["credentials-string-legacy"]},
            "u":{"monkey":"monkey-keep","keyboard":"keyboard-keep"}
        }}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("system/auth.json"),
        r#"{"d":{"type":"oauth","refreshToken":"refresh-only"},"e":{"type":"api_key"},"f":{"note":"hi"},"g":{"auth":{"type":"oauth"}},"h":{"credentials":{"note":"hi"}},"i":{"auth":{"refreshToken":"nested-refresh"}},"j":{"credentials":{"apiKey":"wadah-key"}}}"#,
    )
    .unwrap();
    store::cleanup_legacy_credential_copies(&dir).unwrap();
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(
        extract_auth_credentials(&auth, "a"),
        Some(("oauth-legacy".to_string(), "oauth"))
    );
    assert_eq!(
        extract_auth_credentials(&auth, "b"),
        Some(("token-legacy".to_string(), "api_key"))
    );
    assert_eq!(
        extract_auth_credentials(&auth, "c"),
        Some(("scanned-only".to_string(), "api_key"))
    );
    // OAuth refresh-only entry is never overwritten by migration.
    assert_eq!(auth["d"]["refreshToken"], "refresh-only");
    assert!(auth["d"]["apiKey"].is_null());
    // Entri type-only/note-only tanpa kredensial tidak menghalangi migrasi.
    assert_eq!(auth["e"]["apiKey"], "type-only-legacy");
    assert_eq!(auth["f"]["apiKey"], "note-only-legacy");
    // Wadah bersarang type-only/note-only juga tidak menghalangi.
    assert_eq!(auth["g"]["apiKey"], "wadah-auth-legacy");
    assert_eq!(auth["h"]["apiKey"], "wadah-credentials-legacy");
    // Refresh/kunci nyata di dalam wadah tetap tidak ditimpa.
    assert_eq!(auth["i"]["auth"]["refreshToken"], "nested-refresh");
    assert!(auth["i"]["apiKey"].is_null());
    assert_eq!(auth["j"]["credentials"]["apiKey"], "wadah-key");
    assert!(auth["j"]["apiKey"].is_null());
    // Bentuk strip-saja dimigrasi, bukan hilang (formal #60).
    assert_eq!(auth["k"]["apiKey"], "apikey-legacy");
    assert_eq!(auth["l"]["apiKey"], "bearer-legacy");
    assert_eq!(auth["m"]["apiKey"], "credentials-legacy");
    assert_eq!(auth["n"]["apiKey"], "secretkey-legacy");
    // Sufiks/array/deep: migrasi sepola strip (re-audit delta5 M1).
    assert_eq!(auth["o"]["apiKey"], "mysecret-legacy");
    assert_eq!(auth["p"]["apiKey"], "mypassphrase-legacy");
    assert_eq!(auth["q"]["apiKey"], "accesskey-legacy");
    assert_eq!(auth["r"]["apiKey"], "credentials-array-legacy");
    assert_eq!(auth["s"]["apiKey"], "credentials-deep-legacy");
    assert_eq!(auth["t"]["apiKey"], "credentials-string-legacy");
    assert!(auth["u"]["apiKey"].is_null());
    let models_raw = std::fs::read_to_string(dir.join("system/models.json")).unwrap();
    for secret in [
        "oauth-legacy",
        "token-legacy",
        "scanned-only",
        "must-not-overwrite",
        "wadah-auth-legacy",
        "wadah-credentials-legacy",
        "must-not-overwrite-nested",
        "must-not-overwrite-wadah",
        "apikey-legacy",
        "bearer-legacy",
        "credentials-legacy",
        "secretkey-legacy",
        "mysecret-legacy",
        "mypassphrase-legacy",
        "accesskey-legacy",
        "credentials-array-legacy",
        "credentials-deep-legacy",
        "credentials-string-legacy",
    ] {
        assert!(!models_raw.contains(secret), "{}", models_raw);
    }
    assert!(models_raw.contains("monkey-keep"), "{}", models_raw);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn credential_stage1_quarantine_failure_stops_and_stale_root_quarantined() {
    let dir = std::env::temp_dir().join(format!(
        "oopbot_cred_quar_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("system")).unwrap();
    // conflicts as a regular file: quarantine cannot proceed, the
    // corrupt original must stay untouched and the write must fail.
    std::fs::write(dir.join("system/conflicts"), "blocker").unwrap();
    std::fs::write(dir.join("system/auth.json"), "{corrupt").unwrap();
    assert!(store::save_auth_key_with_home(&dir, None, "google", "fresh", None).is_err());
    assert_eq!(
        std::fs::read_to_string(dir.join("system/auth.json")).unwrap(),
        "{corrupt"
    );
    std::fs::remove_file(dir.join("system/conflicts")).unwrap();

    // Corrupt system auth + stale valid root auth: both quarantined,
    // the rotated-away root key cannot resurrect via fallback.
    std::fs::write(
        dir.join("auth.json"),
        r#"{"google":{"apiKey":"stale-root-secret"}}"#,
    )
    .unwrap();
    store::save_auth_key_with_home(&dir, None, "google", "fresh", None).unwrap();
    assert!(!dir.join("auth.json").exists());
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(
        extract_auth_credentials(&auth, "google"),
        Some(("fresh".to_string(), "api_key"))
    );
    let conflicts: Vec<_> = std::fs::read_dir(dir.join("system/conflicts"))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(conflicts.len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn credential_stage1_logout_purges_legacy_and_env_mirror() {
    let dir = std::env::temp_dir().join(format!(
        "oopbot_cred_logout_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("system")).unwrap();
    std::fs::write(
        dir.join("system/auth.json"),
        r#"{"google":{"apiKey":"active-secret"}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("auth.json"),
        r#"{"google":{"apiKey":"root-secret"},"other":{"apiKey":"keep"}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("system/models.json"),
        r#"{"providers":{"google":{"apiKey":"legacy-secret","scannedApiKey":"legacy-secret"}}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("system/.env"),
        "GEMINI_API_KEY=active-secret\nOTHER=1\n",
    )
    .unwrap();
    std::fs::write(dir.join(".env"), "GOOGLE_API_KEY=active-secret\n").unwrap();

    store::remove_auth_key_with_home(&dir, None, "google").unwrap();
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(extract_auth_credentials(&auth, "google"), None);
    let root_auth = read_json_file(&dir.join("auth.json"));
    assert_eq!(extract_auth_credentials(&root_auth, "google"), None);
    assert_eq!(
        extract_auth_credentials(&root_auth, "other"),
        Some(("keep".to_string(), "api_key"))
    );
    let models_raw = std::fs::read_to_string(dir.join("system/models.json")).unwrap();
    assert!(!models_raw.contains("legacy-secret"), "{}", models_raw);
    assert!(!std::fs::read_to_string(dir.join("system/.env"))
        .unwrap()
        .contains("active-secret"));
    assert!(!std::fs::read_to_string(dir.join(".env"))
        .unwrap()
        .contains("active-secret"));

    // Empty save is logout too, and rotation updates the mirror.
    std::fs::write(dir.join("system/.env"), "GEMINI_API_KEY=old\n").unwrap();
    store::save_auth_key_with_home(&dir, None, "google", "rotated", None).unwrap();
    assert!(std::fs::read_to_string(dir.join("system/.env"))
        .unwrap()
        .contains("GEMINI_API_KEY=rotated"));
    store::save_auth_key_with_home(&dir, None, "google", "", None).unwrap();
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(extract_auth_credentials(&auth, "google"), None);
    assert!(!std::fs::read_to_string(dir.join("system/.env"))
        .unwrap()
        .contains("rotated"));
    // Purge atas models korup: karantina, bukan ditimpa {}.
    std::fs::write(dir.join("models.json"), "{corrupt-other-key").unwrap();
    store::save_auth_key_with_home(&dir, None, "google", "again", None).unwrap();
    assert!(!dir.join("models.json").exists());
    let conflicts: Vec<_> = std::fs::read_dir(dir.join("conflicts"))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(
        std::fs::read_to_string(conflicts[0].path()).unwrap(),
        "{corrupt-other-key"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn credential_stage1_root_models_cleanup_and_env_sync_failure() {
    let dir = std::env::temp_dir().join(format!(
        "oopbot_cred_root_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("system")).unwrap();
    // System models tanpa kunci, root legacy ber-kunci: cleanup
    // tunak memigrasi root lalu men-strip-nya (Major Lina).
    std::fs::write(
        dir.join("system/models.json"),
        r#"{"providers":{"custom":{"baseUrl":"https://example.test"}}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("models.json"),
        r#"{"providers":{"custom":{"api_key":"root-legacy-secret"},"other":{"bearer":"root-other-secret"}}}"#,
    )
    .unwrap();
    store::cleanup_legacy_credential_copies(&dir).unwrap();
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(auth["custom"]["apiKey"], "root-legacy-secret");
    assert_eq!(auth["other"]["apiKey"], "root-other-secret");
    let root_raw = std::fs::read_to_string(dir.join("models.json")).unwrap();
    assert!(!root_raw.contains("root-legacy-secret"), "{}", root_raw);
    assert!(!root_raw.contains("root-other-secret"), "{}", root_raw);

    // Sinkron .env gagal (.env berupa direktori): auth tidak
    // berubah, kunci lama tetap otoritatif (Major Lina).
    std::fs::write(
        dir.join("system/auth.json"),
        r#"{"google":{"apiKey":"before-secret"}}"#,
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("system/.env")).unwrap();
    assert!(store::save_auth_key_with_home(&dir, None, "google", "after-secret", None).is_err());
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(
        extract_auth_credentials(&auth, "google"),
        Some(("before-secret".to_string(), "api_key"))
    );
    assert!(store::remove_auth_key_with_home(&dir, None, "google").is_err());
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(
        extract_auth_credentials(&auth, "google"),
        Some(("before-secret".to_string(), "api_key"))
    );

    // Purge gagal (re-audit delta5 M3): sebelum auth tertulis
    // cermin rollback + auth utuh; sesudah auth tertulis cermin
    // TIDAK rollback ke kunci lama. Provider kustom: retry
    // membaca old_key dari auth, jadi cermin lama permanen bila
    // rollback keliru. Root mengabaikan chmod: lewati sel ini.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let is_root = std::fs::read_to_string("/proc/self/status")
            .map(|t| t.lines().any(|l| l.starts_with("Uid:\t0\t")))
            .unwrap_or(false);
        if !is_root {
            let _ = std::fs::remove_dir_all(dir.join("system/.env"));
            std::fs::write(
                dir.join("system/auth.json"),
                r#"{"custom":{"apiKey":"old-custom"}}"#,
            )
            .unwrap();
            std::fs::write(dir.join("system/.env"), "OOPBOT_API_KEY=old-custom\n").unwrap();
            std::fs::write(
                dir.join("models.json"),
                r#"{"providers":{"custom":{"apiKey":"old-custom"}}}"#,
            )
            .unwrap();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
            let purge_fail = store::save_auth_key_with_home(&dir, None, "custom", "new-custom", None);
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(purge_fail.is_err());
            let auth = read_json_file(&dir.join("system/auth.json"));
            assert_eq!(
                extract_auth_credentials(&auth, "custom"),
                Some(("old-custom".to_string(), "api_key"))
            );
            assert_eq!(
                std::fs::read_to_string(dir.join("system/.env")).unwrap(),
                "OOPBOT_API_KEY=old-custom\n"
            );
            // Purge models lolos, auth tertulis, purge auth root
            // gagal (dir akar readonly): error keras, tapi auth
            // dan cermin sama-sama kunci baru.
            std::fs::remove_file(dir.join("models.json")).unwrap();
            std::fs::write(
                dir.join("auth.json"),
                r#"{"custom":{"apiKey":"old-custom"}}"#,
            )
            .unwrap();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
            let post_commit_fail = store::save_auth_key_with_home(&dir, None, "custom", "new-custom", None);
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(post_commit_fail.is_err());
            let auth = read_json_file(&dir.join("system/auth.json"));
            assert_eq!(
                extract_auth_credentials(&auth, "custom"),
                Some(("new-custom".to_string(), "api_key"))
            );
            assert_eq!(
                std::fs::read_to_string(dir.join("system/.env")).unwrap(),
                "OOPBOT_API_KEY=new-custom\n"
            );
            // Retry menyembuhkan sisa root.
            store::save_auth_key_with_home(&dir, None, "custom", "new-custom", None).unwrap();
            let root_auth = read_json_file(&dir.join("auth.json"));
            assert_eq!(extract_auth_credentials(&root_auth, "custom"), None);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn env_mirror_non_utf8_sync_fails_and_files_unchanged() {
    // Tes seam Fase B env_mirror (C3 penyempitan 4): .env
    // non-UTF8 membuat snapshot None dan sinkron gagal sebelum
    // step; berkas byte-identik, auth tidak berubah. Sel dedup
    // HOME diterima tak teruji tertulis (mutasi HOME
    // process-global balapan tes paralel).
    let dir = std::env::temp_dir().join(format!(
        "oopbot_env_mirror_nonutf8_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("system")).unwrap();
    std::fs::write(
        dir.join("system/auth.json"),
        r#"{"google":{"apiKey":"before-secret"}}"#,
    )
    .unwrap();
    let bad_env: &[u8] = b"GEMINI_API_KEY=\xff\xfe\n";
    std::fs::write(dir.join("system/.env"), bad_env).unwrap();
    assert!(store::save_auth_key_with_home(&dir, None, "google", "after-secret", None).is_err());
    assert_eq!(std::fs::read(dir.join("system/.env")).unwrap(), bad_env);
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(
        extract_auth_credentials(&auth, "google"),
        Some(("before-secret".to_string(), "api_key"))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn credential_stage1_custom_env_var_recorded_rotation_and_logout() {
    // Debt logout .env kustom: variabel kustom bernilai kunci
    // dicatat namanya di entri auth (envMirrorVars), ikut
    // rotasi, dan terhapus saat logout hanya bila nilainya
    // masih kunci lama. Katalog/OOPBOT_API_KEY tidak tercatat.
    let dir = std::env::temp_dir().join(format!(
        "oopbot_cred_custom_env_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("system")).unwrap();
    std::fs::write(
        dir.join("system/.env"),
        "CUSTOM_KEY=key-one\nOOPBOT_API_KEY=key-one\nGEMINI_API_KEY=key-one\nOTHER=1\n",
    )
    .unwrap();
    store::save_auth_key_with_home(&dir, None, "custom-provider", "key-one", None).unwrap();
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(
        auth["custom-provider"]["envMirrorVars"],
        json!(["CUSTOM_KEY"]),
        "{}",
        auth
    );
    // Rotasi: variabel tercatat + OOPBOT ikut kunci baru,
    // katalog provider lain tidak disentuh.
    store::save_auth_key_with_home(&dir, None, "custom-provider", "key-two", None).unwrap();
    let env = std::fs::read_to_string(dir.join("system/.env")).unwrap();
    assert!(env.contains("CUSTOM_KEY=key-two"), "{}", env);
    assert!(env.contains("OOPBOT_API_KEY=key-two"), "{}", env);
    assert!(env.contains("GEMINI_API_KEY=key-one"), "{}", env);
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(
        auth["custom-provider"]["envMirrorVars"],
        json!(["CUSTOM_KEY"])
    );
    // Nilai diganti pengguna sebelum logout: tidak dihapus.
    std::fs::write(
        dir.join("system/.env"),
        "CUSTOM_KEY=user-value\nOOPBOT_API_KEY=key-two\nOTHER=1\n",
    )
    .unwrap();
    store::remove_auth_key_with_home(&dir, None, "custom-provider").unwrap();
    let env = std::fs::read_to_string(dir.join("system/.env")).unwrap();
    assert!(env.contains("CUSTOM_KEY=user-value"), "{}", env);
    assert!(!env.contains("key-two"), "{}", env);
    assert!(env.contains("OTHER=1"), "{}", env);
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(extract_auth_credentials(&auth, "custom-provider"), None);

    // Logout menghapus variabel tercatat yang masih kunci lama.
    std::fs::write(dir.join("system/.env"), "CUSTOM_KEY=key-a\nOTHER=1\n").unwrap();
    store::save_auth_key_with_home(&dir, None, "custom-provider", "key-a", None).unwrap();
    store::remove_auth_key_with_home(&dir, None, "custom-provider").unwrap();
    let env = std::fs::read_to_string(dir.join("system/.env")).unwrap();
    assert!(!env.contains("CUSTOM_KEY"), "{}", env);
    assert!(env.contains("OTHER=1"), "{}", env);

    // Entri lama tanpa catatan: logout memindai kunci lama
    // (kandidat formal #65), variabel kustom ikut terhapus;
    // save baru di atas entri lama mencatat + memperbaruinya.
    std::fs::write(
        dir.join("system/auth.json"),
        r#"{"custom-provider":{"type":"api_key","apiKey":"legacy-key"}}"#,
    )
    .unwrap();
    std::fs::write(dir.join("system/.env"), "CUSTOM_KEY=legacy-key\nOTHER=1\n").unwrap();
    store::remove_auth_key_with_home(&dir, None, "custom-provider").unwrap();
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(extract_auth_credentials(&auth, "custom-provider"), None);
    let env = std::fs::read_to_string(dir.join("system/.env")).unwrap();
    assert!(!env.contains("CUSTOM_KEY"), "{}", env);
    assert!(!env.contains("legacy-key"), "{}", env);
    assert!(env.contains("OTHER=1"), "{}", env);
    std::fs::write(
        dir.join("system/auth.json"),
        r#"{"custom-provider":{"type":"api_key","apiKey":"legacy-key"}}"#,
    )
    .unwrap();
    std::fs::write(dir.join("system/.env"), "CUSTOM_KEY=legacy-key\n").unwrap();
    store::save_auth_key_with_home(&dir, None, "custom-provider", "fresh-key", None).unwrap();
    let env = std::fs::read_to_string(dir.join("system/.env")).unwrap();
    assert!(env.contains("CUSTOM_KEY=fresh-key"), "{}", env);
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(
        auth["custom-provider"]["envMirrorVars"],
        json!(["CUSTOM_KEY"])
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn credential_stage1_custom_env_inline_comment_recorded_and_logout() {
    // Medium @review #199: variabel kustom berkomentar sebaris
    // harus tercatat dan terhapus saat logout; `#` di dalam
    // nilai berkutip bukan komentar dan utuh; komentar
    // pengguna dipertahankan penulisan ulang sinkron; katalog
    // berkomentar sebaris berperilaku sama.
    let dir = std::env::temp_dir().join(format!(
        "oopbot_cred_custom_env_comment_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("system")).unwrap();
    std::fs::write(
        dir.join("system/.env"),
        "CUSTOM_KEY=key#one # catatan saya\nQUOTED=\"ke#y\" # berkutip\nOTHER=\"x # y\"\nGEMINI_API_KEY=gem-old # katalog\n",
    )
    .unwrap();
    store::save_auth_key_with_home(&dir, None, "custom-provider", "key#one", None).unwrap();
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(
        auth["custom-provider"]["envMirrorVars"],
        json!(["CUSTOM_KEY"]),
        "{}",
        auth
    );
    // Rotasi memperbarui variabel tercatat, komentar utuh,
    // nilai berkutip `#` tidak disentuh.
    store::save_auth_key_with_home(&dir, None, "custom-provider", "key-two", None).unwrap();
    let env = std::fs::read_to_string(dir.join("system/.env")).unwrap();
    assert!(env.contains("CUSTOM_KEY=key-two # catatan saya"), "{}", env);
    assert!(env.contains("QUOTED=\"ke#y\" # berkutip"), "{}", env);
    assert!(env.contains("OTHER=\"x # y\""), "{}", env);
    // Logout menghapus variabel tercatat beserta komentarnya,
    // kunci tidak tertinggal hidup.
    store::remove_auth_key_with_home(&dir, None, "custom-provider").unwrap();
    let env = std::fs::read_to_string(dir.join("system/.env")).unwrap();
    assert!(!env.contains("CUSTOM_KEY"), "{}", env);
    assert!(!env.contains("key-two"), "{}", env);
    assert!(env.contains("OTHER=\"x # y\""), "{}", env);

    // Nilai berkutip mengandung `#` dan sama dengan kunci:
    // tercatat persis, logout menghapusnya.
    std::fs::write(dir.join("system/.env"), "CUSTOM_KEY=\"ke#y\" # catatan\n").unwrap();
    store::save_auth_key_with_home(&dir, None, "custom-provider", "ke#y", None).unwrap();
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(
        auth["custom-provider"]["envMirrorVars"],
        json!(["CUSTOM_KEY"])
    );
    store::remove_auth_key_with_home(&dir, None, "custom-provider").unwrap();
    let env = std::fs::read_to_string(dir.join("system/.env")).unwrap();
    assert!(!env.contains("CUSTOM_KEY"), "{}", env);
    assert!(!env.contains("ke#y"), "{}", env);

    // Katalog berkomentar sebaris: rotasi memperbarui +
    // komentar utuh, logout menghapus.
    std::fs::write(
        dir.join("system/.env"),
        "GEMINI_API_KEY=gem-old # katalog saya\nOTHER=1\n",
    )
    .unwrap();
    store::save_auth_key_with_home(&dir, None, "google", "gem-new", None).unwrap();
    let env = std::fs::read_to_string(dir.join("system/.env")).unwrap();
    assert!(
        env.contains("GEMINI_API_KEY=gem-new # katalog saya"),
        "{}",
        env
    );
    store::remove_auth_key_with_home(&dir, None, "google").unwrap();
    let env = std::fs::read_to_string(dir.join("system/.env")).unwrap();
    assert!(!env.contains("GEMINI_API_KEY"), "{}", env);
    assert!(env.contains("OTHER=1"), "{}", env);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn credential_stage1_custom_env_added_after_save_logout_scans_old_key() {
    // Kandidat formal #65: variabel kustom ditambah sesudah
    // save terakhir belum tercatat di envMirrorVars; logout
    // langsung memindai kunci lama dan menghapusnya, gerbang
    // nilai == kunci lama tetap menjaga nilai yang diganti.
    let dir = std::env::temp_dir().join(format!(
        "oopbot_cred_custom_env_late_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("system")).unwrap();
    std::fs::write(dir.join("system/.env"), "OTHER=1\n").unwrap();
    store::save_auth_key_with_home(&dir, None, "custom-provider", "key-one", None).unwrap();
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(auth["custom-provider"]["envMirrorVars"], json!(null));
    // Cermin kustom ditambah sesudah save, tanpa save lagi.
    std::fs::write(
        dir.join("system/.env"),
        "CUSTOM2=key-one\nCUSTOM3=user-value\nOTHER=1\n",
    )
    .unwrap();
    store::remove_auth_key_with_home(&dir, None, "custom-provider").unwrap();
    let env = std::fs::read_to_string(dir.join("system/.env")).unwrap();
    assert!(!env.contains("CUSTOM2"), "{}", env);
    assert!(!env.contains("key-one"), "{}", env);
    assert!(env.contains("CUSTOM3=user-value"), "{}", env);
    assert!(env.contains("OTHER=1"), "{}", env);
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(extract_auth_credentials(&auth, "custom-provider"), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn credential_fields_seam_characterization() {
    // Karakterisasi seam credential_fields (Fase B langkah 2):
    // nama sah ber-sufiks key netral tidak strip, objek auth
    // ber-isi non-kredensial dipertahankan bersih, array
    // bersarang ikut dibersihkan.
    let mut value = json!({
        "primaryKey": "primary-keep",
        "sortKey": "sort-keep",
        "monkey": "monkey-keep",
        "auth": { "type": "oauth", "refreshToken": "refresh-secret" },
        "items": [{ "clientSecret": "nested-secret", "label": "keep" }]
    });
    store::strip_credential_fields(&mut value);
    assert_eq!(value["primaryKey"], "primary-keep");
    assert_eq!(value["sortKey"], "sort-keep");
    assert_eq!(value["monkey"], "monkey-keep");
    assert_eq!(value["auth"]["type"], "oauth");
    assert!(value["auth"].get("refreshToken").is_none());
    assert!(value["items"][0].get("clientSecret").is_none());
    assert_eq!(value["items"][0]["label"], "keep");
}

#[test]
fn legacy_seam_cleanup_idempotent_and_exclude() {
    // Karakterisasi seam legacy (Fase B langkah 3): cleanup
    // tunak idempoten (jalan kedua nol perubahan), dan
    // migrate dengan exclude tidak menyentuh provider itu.
    let dir = std::env::temp_dir().join(format!(
        "oopbot_legacy_seam_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("system")).unwrap();
    std::fs::write(
        dir.join("system/models.json"),
        r#"{"providers":{"a":{"apiKey":"legacy-a"},"b":{"apiKey":"legacy-b"}}}"#,
    )
    .unwrap();
    let models = read_json_file(&dir.join("system/models.json"));
    store::migrate_legacy_models_keys(&dir, &models, Some("b")).unwrap();
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(
        extract_auth_credentials(&auth, "a"),
        Some(("legacy-a".to_string(), "api_key"))
    );
    assert!(extract_auth_credentials(&auth, "b").is_none());
    store::cleanup_legacy_credential_copies(&dir).unwrap();
    let auth_once = std::fs::read(dir.join("system/auth.json")).unwrap();
    let models_once = std::fs::read(dir.join("system/models.json")).unwrap();
    store::cleanup_legacy_credential_copies(&dir).unwrap();
    assert_eq!(
        std::fs::read(dir.join("system/auth.json")).unwrap(),
        auth_once
    );
    assert_eq!(
        std::fs::read(dir.join("system/models.json")).unwrap(),
        models_once
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auth_read_seam_extract_and_purge_characterization() {
    // Karakterisasi seam auth_read (Fase B langkah auth PR1):
    // token fallback mengikuti type terdeklarasi, apiKey menang
    // atas access tanpa type oauth, dan remove mempurge salinan
    // models + auth root provider itu saja.
    let doc = json!({
        "oauth-tok": { "type": "oauth", "token": "tok-oauth" },
        "plain-tok": { "token": "tok-plain" },
        "both": { "access": "acc-1", "apiKey": "key-1" }
    });
    assert_eq!(
        extract_auth_credentials(&doc, "oauth-tok"),
        Some(("tok-oauth".to_string(), "oauth"))
    );
    assert_eq!(
        extract_auth_credentials(&doc, "plain-tok"),
        Some(("tok-plain".to_string(), "api_key"))
    );
    assert_eq!(
        extract_auth_credentials(&doc, "both"),
        Some(("key-1".to_string(), "api_key"))
    );
    let dir = std::env::temp_dir().join(format!(
        "oopbot_auth_read_seam_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("system")).unwrap();
    std::fs::write(
        dir.join("system/auth.json"),
        r#"{"p":{"apiKey":"live-p"},"q":{"apiKey":"live-q"}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("auth.json"),
        r#"{"p":{"apiKey":"root-p"},"q":{"apiKey":"root-q"}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("system/models.json"),
        r#"{"providers":{"p":{"apiKey":"models-p","label":"keep"}}}"#,
    )
    .unwrap();
    store::remove_auth_key_with_home(&dir, None, "p").unwrap();
    let root = read_json_file(&dir.join("auth.json"));
    assert!(root.get("p").is_none());
    assert_eq!(root["q"]["apiKey"], "root-q");
    let models = read_json_file(&dir.join("system/models.json"));
    assert!(models["providers"]["p"].get("apiKey").is_none());
    assert_eq!(models["providers"]["p"]["label"], "keep");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auth_write_seam_empty_key_logout_and_override_noop() {
    let dir = std::env::temp_dir().join(format!(
        "oopbot_auth_write_seam_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("system")).unwrap();
    std::fs::write(
        dir.join("system/auth.json"),
        r#"{"p":{"type":"api_key","apiKey":"live-p"}}"#,
    )
    .unwrap();
    // Kunci kosong = logout, bukan membiarkan kunci lama hidup.
    store::save_auth_key_with_home(&dir, None, "p", "  ", None).unwrap();
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert!(auth.get("p").is_none());
    // Patch override bukan objek = no-op, models tidak dibuat.
    store::save_model_override(&dir, "p", "m", &serde_json::json!("bukan-objek")).unwrap();
    assert!(!dir.join("system/models.json").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn credential_stage1_env_sync_failure_error_names_mirror_path() {
    // Debt C3 rollback-menyebut-path: sinkron cermin gagal,
    // error menyebut path berkas cermin yang gagal (tanpa nilai
    // kunci), auth tidak berubah, berkas utuh.
    let dir = std::env::temp_dir().join(format!(
        "oopbot_cred_envpath_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("system")).unwrap();
    std::fs::write(
        dir.join("system/auth.json"),
        r#"{"google":{"apiKey":"before-secret"}}"#,
    )
    .unwrap();
    // .env non-UTF8: baca sinkron gagal keras.
    std::fs::write(dir.join("system/.env"), [0xff, 0xfe, b'\n']).unwrap();
    let err = store::save_auth_key_with_home(&dir, None, "google", "after-secret", None).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains(&dir.join("system/.env").display().to_string()),
        "error harus menyebut path cermin gagal: {}",
        msg
    );
    assert!(!msg.contains("before-secret"), "{}", msg);
    assert!(!msg.contains("after-secret"), "{}", msg);
    let auth = read_json_file(&dir.join("system/auth.json"));
    assert_eq!(
        extract_auth_credentials(&auth, "google"),
        Some(("before-secret".to_string(), "api_key"))
    );
    assert_eq!(
        std::fs::read(dir.join("system/.env")).unwrap(),
        vec![0xff, 0xfe, b'\n']
    );
    let _ = std::fs::remove_dir_all(&dir);
}
