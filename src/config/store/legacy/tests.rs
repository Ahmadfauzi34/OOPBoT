use super::legacy_provider_key;
use serde_json::{json, Value};

fn nested(depth: usize, leaf: Value) -> Value {
    let mut value = leaf;
    for _ in 0..depth {
        value = json!({ "wrap": value });
    }
    value
}

#[test]
fn bfs_depth_grid() {
    for depth in [16usize, 17, 100] {
        let entry = nested(depth, json!({ "apiKey": "deep-key" }));
        assert_eq!(
            legacy_provider_key(&entry).map(|(k, _)| k),
            Some("deep-key".to_string()),
            "depth {depth}"
        );
    }
}

#[test]
fn bfs_shallow_candidate_beats_deep() {
    let mut entry = nested(20, json!({ "apiKey": "deep-key" }));
    entry["apiKey"] = json!("shallow-key");
    assert_eq!(
        legacy_provider_key(&entry).map(|(k, _)| k),
        Some("shallow-key".to_string())
    );
}

#[test]
fn bfs_deep_only_candidate_harvested() {
    // False-positive cell: unrelated deep structure is
    // harvested when no shallower candidate exists.
    let entry = nested(30, json!({ "credentials": { "apiKey": "fp-key" } }));
    assert_eq!(
        legacy_provider_key(&entry).map(|(k, _)| k),
        Some("fp-key".to_string())
    );
}

#[test]
fn bfs_deep_array_candidate_harvested() {
    let mut value = json!({ "apiKey": "array-key" });
    for _ in 0..20 {
        value = json!([value]);
    }
    let entry = json!({ "credentials": value });
    assert_eq!(
        legacy_provider_key(&entry).map(|(k, _)| k),
        Some("array-key".to_string())
    );
}

#[test]
fn strip_only_pointers_not_harvested() {
    for name in ["tokenFile", "truststore", "serviceAccountJson"] {
        let entry = json!({ name: "/path/value", "apiKey": "real-key" });
        assert_eq!(
            legacy_provider_key(&entry).map(|(k, _)| k),
            Some("real-key".to_string()),
            "{name}"
        );
        let only = json!({ name: "/path/value" });
        assert_eq!(legacy_provider_key(&only), None, "{name}");
    }
    let entry = json!({ "clientAssertion": "assert-key" });
    assert_eq!(
        legacy_provider_key(&entry).map(|(k, _)| k),
        Some("assert-key".to_string())
    );
}

#[test]
fn strip_only_array_and_presence_cells() {
    let only = json!({ "tokenFiles": ["/path/value"] });
    assert_eq!(legacy_provider_key(&only), None);
    let entry = json!({
        "tokenFiles": ["/path/value"], "apiKey": "real-key"
    });
    assert_eq!(
        legacy_provider_key(&entry).map(|(k, _)| k),
        Some("real-key".to_string())
    );
    assert!(!super::auth_entry_has_credential(
        &json!({ "tokenFile": "/path/value" })
    ));
    assert!(super::auth_entry_has_credential(
        &json!({ "apiKey": "real-key" })
    ));
    assert!(!super::auth_entry_has_credential(
        &json!({ "auth": { "tokenFile": "/path/value" } })
    ));
}
