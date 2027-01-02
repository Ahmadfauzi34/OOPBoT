use super::env_file_paths;
use std::path::{Path, PathBuf};

#[test]
fn env_file_paths_dedup_cells() {
    let home = Path::new("/home/u");
    let same = Path::new("/home/u/.config/oopbot");
    assert_eq!(env_file_paths(same, Some(home)).len(), 2);
    assert_eq!(env_file_paths(Path::new("/cfg"), Some(home)).len(), 3);
    assert_eq!(env_file_paths(Path::new("/cfg"), None).len(), 2);
    // Empty HOME: relative path, pinned as-is.
    let paths = env_file_paths(Path::new("/cfg"), Some(Path::new("")));
    assert!(paths.contains(&PathBuf::from(".config/oopbot/.env")));
}

#[test]
fn save_with_temp_home_writes_mirror_once() {
    let root = std::env::temp_dir().join(format!(
        "oopbot-home-seam-{}",
        std::process::id()
    ));
    let config = root.join("config");
    let home = root.join("home");
    let mirror = home.join(".config/oopbot/.env");
    std::fs::create_dir_all(mirror.parent().unwrap()).unwrap();
    std::fs::write(&mirror, "GEMINI_API_KEY=old\n").unwrap();
    crate::config::store::save_auth_key_with_home(
        &config,
        Some(&home),
        "google",
        "fresh-key",
        None,
    )
    .unwrap();
    let content = std::fs::read_to_string(&mirror).unwrap();
    assert_eq!(content.matches("GEMINI_API_KEY=fresh-key").count(), 1);
    assert!(!content.contains("old"));
    let _ = std::fs::remove_dir_all(&root);
}
