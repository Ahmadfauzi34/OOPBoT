use super::{
    capped_names, collect_notes, failure_data, migrate_log_lines, BestEffortNotes, LandedNotes,
    RestoreSkips,
};

#[test]
fn migrate_log_lines_both_cells() {
    assert!(migrate_log_lines(&Ok(Vec::new())).is_empty());
    assert_eq!(
        migrate_log_lines(&Ok(vec!["satu".into(), "dua".into()])),
        [
            "[oopbot] migrasi system/ sebagian gagal: satu",
            "[oopbot] migrasi system/ sebagian gagal: dua",
        ]
    );
    assert_eq!(
        migrate_log_lines(&Err("probe".into())),
        ["[oopbot] migrasi system/ gagal (probe); entri mesin tetap dibaca dari root"]
    );
}

fn temp_root(label: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "oopbot-{}-{}-{}",
        label,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

#[test]
fn best_effort_notes_code_once_retained_only_existing() {
    let root = temp_root("best-effort-notes");
    let config = root.join("config");
    std::fs::create_dir_all(config.join("system")).unwrap();
    std::fs::write(config.join("auth.json"), "{}").unwrap();
    std::fs::write(config.join("system/models.json"), "{}").unwrap();

    let ok = collect_notes(&config, Ok(Vec::new()), Ok(()));
    assert!(ok.codes.is_empty() && ok.retained_paths.is_empty());

    let migrate_failed = collect_notes(&config, Err("probe".into()), Ok(()));
    assert_eq!(migrate_failed.codes, ["best_effort_failed"]);
    assert_eq!(
        migrate_failed.retained_paths,
        [config.join("auth.json").to_string_lossy().to_string()]
    );

    let both_failed = collect_notes(
        &config,
        Ok(vec!["satu entri gagal".into()]),
        Err("cleanup".into()),
    );
    assert_eq!(both_failed.codes, ["best_effort_failed"]);
    assert_eq!(
        both_failed.retained_paths,
        [
            config.join("auth.json").to_string_lossy().to_string(),
            config
                .join("system/models.json")
                .to_string_lossy()
                .to_string()
        ]
    );
    let skips = RestoreSkips {
        credentials_skipped: vec!["auth.json".into(), ".env".into()],
        ..Default::default()
    };
    let data = both_failed.success_data(skips, LandedNotes::default());
    assert_eq!(data["receiptCodes"][0], "best_effort_failed");
    assert_eq!(data["credentialsSkipped"].as_array().unwrap().len(), 2);
    assert!(data.get("landedWarning").is_none());
    // Landed warning merges ahead of best-effort: codes
    // once, retained only existing, legacy only existing,
    // skip count preserved (formal #90 candidates).
    let kept = root.join("kept");
    std::fs::write(&kept, "x").unwrap();
    let landed = LandedNotes {
        codes: vec!["staging_retained", "staging_retained"],
        retained: vec![kept.clone(), root.join("gone")],
        warning: Some("Restore landed but cleanup failed".into()),
        legacy: vec![
            ("stagingRetained", kept.clone()),
            ("preservedRetained", root.join("gone")),
        ],
    };
    let skips = RestoreSkips {
        credentials_skipped: vec!["auth.json".into()],
        ..Default::default()
    };
    let data = both_failed.success_data(skips, landed);
    assert_eq!(
        data["receiptCodes"],
        serde_json::json!(["staging_retained", "best_effort_failed"])
    );
    assert_eq!(data["retainedPaths"][0], kept.to_string_lossy().as_ref());
    assert_eq!(data["stagingRetained"], kept.to_string_lossy().as_ref());
    assert!(data.get("preservedRetained").is_none());
    assert_eq!(data["restored"], true);
    assert_eq!(data["landedWarning"], "Restore landed but cleanup failed");
    assert_eq!(data["credentialsSkipped"], serde_json::json!(["auth.json"]));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn best_effort_vanished_retained_not_named_or_counted() {
    let root = temp_root("best-effort-vanished");
    std::fs::create_dir_all(&root).unwrap();
    let kept: Vec<String> = (0..16)
        .map(|i| {
            let path = root.join(format!("kept-{i}"));
            std::fs::write(&path, "x").unwrap();
            path.to_string_lossy().to_string()
        })
        .collect();
    let mut retained = kept.clone();
    retained.push(root.join("gone").to_string_lossy().to_string());
    let notes = BestEffortNotes {
        codes: vec!["best_effort_failed"],
        retained_paths: retained,
    };
    let data = notes.success_data(RestoreSkips::default(), LandedNotes::default());
    assert_eq!(data["retainedPaths"].as_array().unwrap().len(), 16);
    assert_eq!(
        data["receiptCodes"],
        serde_json::json!(["best_effort_failed"])
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn failure_data_code_once_retained_only_existing() {
    let root = temp_root("failure-data");
    std::fs::create_dir_all(&root).unwrap();
    let kept = root.join("kept");
    std::fs::write(&kept, "x").unwrap();
    let data = failure_data(
        &["rollback_incomplete", "rollback_incomplete"],
        &[kept.clone(), kept.clone(), root.join("gone")],
    );
    assert_eq!(data["receiptCodes"], serde_json::json!(["rollback_incomplete"]));
    assert_eq!(
        data["retainedPaths"],
        serde_json::json!([kept.to_string_lossy()])
    );
    assert_eq!(failure_data(&[], &[root.join("gone")]), serde_json::json!({}));
    // 17 existing paths truncate coded; exactly 16 does not.
    let many: Vec<_> = (0..17)
        .map(|i| {
            let path = root.join(format!("many-{i}"));
            std::fs::write(&path, "x").unwrap();
            path
        })
        .collect();
    let capped = failure_data(&[], &many);
    assert_eq!(capped["retainedPaths"].as_array().unwrap().len(), 16);
    assert_eq!(capped["receiptCodes"], serde_json::json!(["retained_truncated"]));
    let exact = failure_data(&[], &many[..16]);
    assert_eq!(exact["receiptCodes"], serde_json::json!([]), "{}", exact);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn failure_data_metadata_error_keeps_path_named() {
    let root = temp_root("failure-metadata-error");
    std::fs::create_dir_all(&root).unwrap();
    let file = root.join("file");
    std::fs::write(&file, "x").unwrap();
    // Under a file: metadata errors, not not-found; the path stays named.
    let under_file = file.join("child");
    let data = failure_data(&["staging_retained"], &[under_file.clone(), root.join("gone")]);
    assert_eq!(
        data["retainedPaths"],
        serde_json::json!([under_file.to_string_lossy()])
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn skip_lists_cap_names_count_whole_corrupt_coded() {
    // Batch A: name lists cap at 16, counts stay whole,
    // corrupt coded, truncated/lossy lists named.
    let many: Vec<String> = (0..20).map(|i| format!("skip-{i}")).collect();
    let (names, count, named) = capped_names(&many);
    assert_eq!(names.len(), 16);
    assert_eq!(count, 20);
    assert!(named);
    let (names, count, named) = capped_names(&["a".into(), "a".into(), "bad\u{fffd}".into()]);
    assert_eq!(names.len(), 2);
    assert_eq!(count, 2);
    assert!(named);
    let skips = RestoreSkips {
        credentials_skipped: many,
        corrupt_config_skipped: vec!["system/a.json".into()],
        non_json_config_skipped: vec!["system/c.toml".into()],
        skipped_links: vec!["workspace/link".into()],
    };
    let data = BestEffortNotes { codes: Vec::new(), retained_paths: Vec::new() }.success_data(skips, LandedNotes::default());
    assert_eq!(data["credentialsSkipped"].as_array().unwrap().len(), 16);
    assert_eq!(data["credentialsSkippedCount"], 20);
    assert_eq!(data["corruptConfigSkippedCount"], 1);
    assert_eq!(data["nonJsonConfigSkippedCount"], 1);
    assert_eq!(data["skippedLinksCount"], 1);
    let codes = data["receiptCodes"].as_array().unwrap();
    assert!(codes.iter().any(|c| c == "corrupt_config_skipped"), "{data}");
    assert!(codes.iter().any(|c| c == "codes_truncated"), "{data}");
}
