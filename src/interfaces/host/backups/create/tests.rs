use super::{create_error, handle_backup_create, pre_staging_error};

#[test]
fn create_seam_archive_excludes_credentials_and_names_skips() {
    let root = std::env::temp_dir().join(format!(
        "oopbot-create-seam-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let config = root.join("config");
    std::fs::create_dir_all(config.join("system")).unwrap();
    std::fs::create_dir_all(config.join("workspace")).unwrap();
    std::fs::write(config.join("system/settings.json"), r#"{"theme":"dark","apiKey":"kunci-rahasia"}"#).unwrap();
    std::fs::write(config.join("system/auth.json"), r#"{"p":{"apiKey":"kunci-rahasia"}}"#).unwrap();
    std::fs::write(config.join(".env"), "CUSTOM_KEY=kunci-rahasia\n").unwrap();
    std::fs::write(config.join("workspace/catatan.txt"), "isi pengguna").unwrap();
    // Falsifier klaim vs batas: area pengguna verbatim
    // untuk nama netral dan apiKey di workspace/models.json,
    // tetapi nama berkas kredensial dikenal dikecualikan
    // di kedalaman berapa pun dan dinamai skipped.
    std::fs::write(config.join("workspace/catatan-rahasia.txt"), "sandi-verbatim").unwrap();
    std::fs::write(config.join("workspace/passwords.txt"), "sandi-dikecualikan").unwrap();
    std::fs::write(
        config.join("workspace/models.json"),
        r#"{"apiKey":"kunci-workspace"}"#,
    )
    .unwrap();
    let result = handle_backup_create(&config, &mut |_, _, _| {});
    assert_eq!(result["ok"], true, "{}", result);
    // Hasil create menampilkan batas yang sama persis
    // dengan manifest, bukan klaim absolut.
    assert_eq!(
        result["data"]["credentialsExcluded"],
        "known-credential-files-and-fields",
        "{}",
        result
    );
    assert_eq!(
        result["data"]["credentialsBound"],
        "known patterns only; workspace/memori/data copied verbatim except known credential file names, neutral-named secrets not recognized",
        "{}",
        result
    );
    let name = result["data"]["backup"]["name"].as_str().unwrap().to_string();
    let archive = root.join("backups").join(&name);
    assert!(archive.is_file(), "{}", archive.display());
    let listing = std::process::Command::new("tar")
        .arg("-tzf")
        .arg(&archive)
        .output()
        .unwrap();
    let listing = String::from_utf8_lossy(&listing.stdout).to_string();
    assert!(listing.contains("manifest.json"), "{}", listing);
    assert!(listing.contains("config/workspace/catatan.txt"), "{}", listing);
    assert!(!listing.contains("auth.json"), "{}", listing);
    assert!(!listing.contains("passwords.txt"), "{}", listing);
    assert!(
        result["data"]["skippedCredentials"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == "workspace/passwords.txt"),
        "{}",
        result
    );
    assert!(!listing.contains(".env"), "{}", listing);
    let manifest = std::process::Command::new("tar")
        .arg("-xzOf")
        .arg(&archive)
        .arg("manifest.json")
        .output()
        .unwrap();
    let manifest = String::from_utf8_lossy(&manifest.stdout).to_string();
    assert!(
        manifest.contains("known-credential-files-and-fields"),
        "{}",
        manifest
    );
    assert!(
        manifest.contains("copied verbatim except known credential file names"),
        "{}",
        manifest
    );
    // Verbatim yang dinyatakan batas memang verbatim di
    // arsip: klaim tidak melebihi bukti dua arah.
    for (entry, needle) in [
        ("config/workspace/catatan-rahasia.txt", "sandi-verbatim"),
        ("config/workspace/models.json", "kunci-workspace"),
    ] {
        let out = std::process::Command::new("tar")
            .arg("-xzOf")
            .arg(&archive)
            .arg(entry)
            .output()
            .unwrap();
        let body = String::from_utf8_lossy(&out.stdout).to_string();
        assert!(body.contains(needle), "{entry}: {body}");
    }
    let settings = std::process::Command::new("tar")
        .arg("-xzOf")
        .arg(&archive)
        .arg("config/system/settings.json")
        .output()
        .unwrap();
    let settings = String::from_utf8_lossy(&settings.stdout).to_string();
    assert!(!settings.contains("kunci-rahasia"), "{}", settings);
    assert!(settings.contains("dark"), "{}", settings);
    // Batch A: clean create omits migrationCount, counts present.
    assert!(result["data"].get("migrationCount").is_none(), "{}", result);
    assert!(result["data"]["skippedCredentialsCount"].as_u64().unwrap() >= 1);
    assert_eq!(result["data"]["corruptConfigSkippedCount"], 0);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn create_error_codes_only_real_retention() {
    let root = std::env::temp_dir().join(format!(
        "oopbot-create-error-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let retained = root.join("staging");
    std::fs::create_dir_all(&retained).unwrap();
    let coded = create_error("failed".into(), vec![retained.clone(), root.join("gone")], 0);
    assert_eq!(coded["data"]["receiptCodes"][0], "staging_retained");
    assert_eq!(
        coded["data"]["retainedPaths"],
        serde_json::json!([retained.to_string_lossy()])
    );
    let clean = create_error("failed".into(), vec![root.join("gone")], 0);
    assert_eq!(clean["data"]["receiptCodes"], serde_json::json!([]));
    // Migration failure is named with its count, clean or retained.
    let migrated = create_error("failed".into(), vec![root.join("gone")], 3);
    assert_eq!(
        migrated["data"]["receiptCodes"],
        serde_json::json!(["migration_incomplete"])
    );
    assert_eq!(migrated["data"]["migrationCount"], 3);
    // Early failure carries the generic pre-staging cause code.
    let early = pre_staging_error("failed".into(), 2);
    assert_eq!(
        early["data"]["receiptCodes"],
        serde_json::json!(["pre_staging_failed", "migration_incomplete"])
    );
    assert_eq!(early["data"]["migrationCount"], 2);
    let early_clean = pre_staging_error("failed".into(), 0);
    assert_eq!(
        early_clean["data"]["receiptCodes"],
        serde_json::json!(["pre_staging_failed"])
    );
    assert!(early_clean["data"]["migrationCount"].is_null());
    let _ = std::fs::remove_dir_all(&root);
}
