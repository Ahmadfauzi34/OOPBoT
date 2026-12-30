use super::*;

fn entries(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

// Karakterisasi seam tar_guard (Fase A PR3) tetap hijau;
// falsifier ambigu Fase A PR4 (C2 Pilihan B) di bawah.
#[test]
fn validate_entries_characterization() {
    assert!(validate_backup_entries(&entries(&[
        "manifest.json",
        "config/",
        "config/settings.json",
        "config/system/models.json",
        "config/system/auth.json",
    ]))
    .is_ok());
    for bad in [
        vec!["manifest.json", "lain.txt"],
        vec!["manifest.json", "config/../keluar"],
        vec!["manifest.json", "config//ganda"],
        vec!["manifest.json", "config/sessions/x"],
        vec!["manifest.json", "config/system/conflicts/x"],
        vec!["manifest.json", "config/a", "config/a"],
    ] {
        // conflicts di system/ lolos validasi (dipurga saat
        // restore); sisanya ditolak.
        let ok = validate_backup_entries(&entries(&bad)).is_ok();
        assert_eq!(ok, bad[1].contains("conflicts"), "{bad:?}");
    }
}

#[test]
fn exclude_escape_characterization() {
    assert_eq!(tar_exclude_escape("biasa/link"), "biasa/link");
    assert_eq!(tar_exclude_escape("[x]"), "\\[x\\]");
    assert_eq!(tar_exclude_escape("star*"), "star\\*");
    assert_eq!(tar_exclude_escape("q?"), "q\\?");
    assert_eq!(tar_exclude_escape("a\\b"), "a\\\\b");
    // Spasi tidak di-escape: pola exclude nama satu-spasi
    // tetap mengenai entrinya (kontrol negatif C2).
    assert_eq!(tar_exclude_escape("my link"), "my link");
}

#[test]
fn manifest_and_link_entries_characterization() {
    let root = std::env::temp_dir().join(format!(
        "oopbot_tar_guard_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let stage = root.join("stage");
    std::fs::create_dir_all(stage.join("config")).unwrap();
    std::fs::write(
        stage.join("manifest.json"),
        format!(
            "{{\"format\":\"{}\",\"version\":{}}}",
            BACKUP_FORMAT, BACKUP_VERSION
        ),
    )
    .unwrap();
    std::fs::write(stage.join("config/settings.json"), "{}").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc", stage.join("config/tautan")).unwrap();
    let archive = root.join("backup.tar.gz");
    let status = std::process::Command::new("tar")
        .arg("-czf")
        .arg(&archive)
        .arg("-C")
        .arg(&stage)
        .arg("manifest.json")
        .arg("config")
        .status()
        .unwrap();
    assert!(status.success());
    let (manifest, listed) = read_backup_manifest_from_tar(&archive).unwrap();
    assert_eq!(manifest["format"], BACKUP_FORMAT);
    assert!(listed.iter().any(|e| e == "config/settings.json"));
    assert!(validate_backup_entries(&listed).is_ok());
    #[cfg(unix)]
    assert_eq!(
        tar_link_entries(&archive).unwrap(),
        vec!["tautan".to_string()]
    );
    // Arsip bukan OOPBoT dan arsip hilang ditolak jujur.
    let asing = root.join("asing.tar.gz");
    std::fs::write(stage.join("manifest.json"), "{}").unwrap();
    assert!(std::process::Command::new("tar")
        .arg("-czf")
        .arg(&asing)
        .arg("-C")
        .arg(&stage)
        .arg("manifest.json")
        .status()
        .unwrap()
        .success());
    assert!(read_backup_manifest_from_tar(&asing).is_err());
    assert!(tar_link_entries(&root.join("tidak-ada.tar.gz")).is_err());
    let _ = std::fs::remove_dir_all(&root);
}

fn listing(list: &[&str]) -> Vec<String> {
    entries(list)
}

#[test]
fn parse_link_entries_scope_and_suffix() {
    // Kontrol negatif Pilihan B: workspace spasi-ganda sah +
    // link bersih satu-spasi lolos, format verbose gaya
    // toybox (tanggal beda) tetap sufiks-cocok.
    let raw = listing(&[
        "manifest.json",
        "config/workspace/my  file.txt",
        "config/my link",
    ]);
    let verbose = listing(&[
        "-rw-r--r-- 0/0 2 Jan 1 00:00 1970 manifest.json",
        "-rw-r--r-- 0/0 2 Jan 1 00:00 1970 config/workspace/my  file.txt",
        "lrwxrwxrwx 0/0 0 Jan 1 00:00 1970 config/my link -> /etc",
    ]);
    assert_eq!(
        parse_link_entries(&raw, &verbose).unwrap(),
        vec!["my link".to_string()]
    );
    // Symlink ber-target config/ sah: hanya rel nama link
    // yang exclude, settings tidak terbuang. Hardlink beda:
    // dua nama satu inode, kedua nama exclude seperti base.
    for (verbose_link, expected) in [
        (
            "lrwxrwxrwx 0/0 0 Jan 1 00:00 1970 config/tautan -> config/settings.json",
            vec!["tautan"],
        ),
        (
            "hrw-r--r-- 0/0 0 Jan 1 00:00 1970 config/tautan link to config/settings.json",
            vec!["tautan", "settings.json"],
        ),
    ] {
        let raw = listing(&[
            "manifest.json",
            "config/settings.json",
            "config/tautan",
        ]);
        let verbose = listing(&[
            "-rw-r--r-- 0/0 2 Jan 1 00:00 1970 manifest.json",
            "-rw-r--r-- 0/0 2 Jan 1 00:00 1970 config/settings.json",
            verbose_link,
        ]);
        assert_eq!(
            parse_link_entries(&raw, &verbose).unwrap(),
            expected,
            "{verbose_link}"
        );
    }
    // Link workspace ambigu tetap ditolak walau non-link lolos.
    let raw = listing(&["manifest.json", "config/workspace/a  b"]);
    let verbose = listing(&[
        "-rw-r--r-- 0/0 2 1970-01-01 00:00 manifest.json",
        "lrwxrwxrwx 0/0 0 1970-01-01 00:00 config/workspace/a  b -> /etc",
    ]);
    let err = parse_link_entries(&raw, &verbose).unwrap_err();
    assert!(err.contains("manually"), "{err}");
    // Baris kelanjutan palsu menyerupai link verbose: sufiks
    // nama mentah tidak cocok, berhenti, bukan exclude palsu.
    let raw = listing(&[
        "manifest.json",
        "config/workspace/a",
        "lrwxrwxrwx 0/0 0 1970-01-01 00:00 config/evil -> /etc",
    ]);
    let verbose = listing(&[
        "-rw-r--r-- 0/0 2 1970-01-01 00:00 manifest.json",
        "-rw-r--r-- 0/0 2 1970-01-01 00:00 config/workspace/a",
        "lrwxrwxrwx 0/0 0 1970-01-01 00:00 config/evil -> /etc",
    ]);
    assert!(parse_link_entries(&raw, &verbose).is_err());
    // Newline tanpa quoting: baris kelanjutan non-entri.
    let raw = listing(&["manifest.json", "config/a", "b"]);
    let verbose = listing(&[
        "-rw-r--r-- 0/0 2 1970-01-01 00:00 manifest.json",
        "lrwxrwxrwx 0/0 0 1970-01-01 00:00 config/a",
        "b -> /etc",
    ]);
    assert!(parse_link_entries(&raw, &verbose).is_err());
}

#[cfg(unix)]
#[test]
fn ambiguous_link_names_rejected_before_extract() {
    // Falsifier arsip buatan: tiap nama link ambigu di config/
    // membuat deteksi Err; kontrol workspace spasi-ganda +
    // link bersih tetap Ok.
    let cases: Vec<Option<&str>> = vec![
        Some("a  b"),
        Some("a\nb"),
        Some("a\tb"),
        Some("x -> y"),
        Some("back\\slash"),
        Some(" lead"),
        Some("trail "),
        None, // non-UTF8 di bawah
    ];
    for (i, name) in cases.iter().enumerate() {
        let root = std::env::temp_dir().join(format!(
            "oopbot_tar_ambigu_{}_{}_{}",
            std::process::id(),
            i,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let stage = root.join("stage");
        std::fs::create_dir_all(stage.join("config/workspace")).unwrap();
        std::fs::write(
            stage.join("manifest.json"),
            format!(
                "{{\"format\":\"{}\",\"version\":{}}}",
                BACKUP_FORMAT, BACKUP_VERSION
            ),
        )
        .unwrap();
        std::fs::write(stage.join("config/settings.json"), "{}").unwrap();
        std::fs::write(stage.join("config/workspace/my  file.txt"), "hi").unwrap();
        match name {
            Some(n) => {
                std::os::unix::fs::symlink("/etc", stage.join("config").join(n)).unwrap()
            }
            None => {
                use std::os::unix::ffi::OsStrExt;
                let bad = std::ffi::OsStr::from_bytes(b"bad\xffname");
                std::os::unix::fs::symlink("/etc", stage.join("config").join(bad)).unwrap()
            }
        }
        let archive = root.join("backup.tar.gz");
        assert!(std::process::Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(&stage)
            .arg("manifest.json")
            .arg("config")
            .status()
            .unwrap()
            .success());
        let err = tar_link_entries(&archive).unwrap_err();
        assert!(err.contains("manually"), "case {name:?}: {err}");
        let _ = std::fs::remove_dir_all(&root);
    }
    // Hardlink spasi-ganda + kontrol negatif dalam satu arsip
    // bersih terpisah.
    let root = std::env::temp_dir().join(format!(
        "oopbot_tar_ambigu_hard_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let stage = root.join("stage");
    std::fs::create_dir_all(stage.join("config/workspace")).unwrap();
    std::fs::write(
        stage.join("manifest.json"),
        format!(
            "{{\"format\":\"{}\",\"version\":{}}}",
            BACKUP_FORMAT, BACKUP_VERSION
        ),
    )
    .unwrap();
    std::fs::write(stage.join("config/settings.json"), "{}").unwrap();
    std::fs::write(stage.join("config/workspace/my  file.txt"), "hi").unwrap();
    std::fs::hard_link(
        stage.join("config/settings.json"),
        stage.join("config/hard  link"),
    )
    .unwrap();
    let archive = root.join("backup.tar.gz");
    assert!(std::process::Command::new("tar")
        .arg("-czf")
        .arg(&archive)
        .arg("-C")
        .arg(&stage)
        .arg("manifest.json")
        .arg("config")
        .status()
        .unwrap()
        .success());
    assert!(tar_link_entries(&archive).is_err());
    std::fs::remove_file(stage.join("config/hard  link")).unwrap();
    std::os::unix::fs::symlink("/etc", stage.join("config/my link")).unwrap();
    assert!(std::process::Command::new("tar")
        .arg("-czf")
        .arg(&archive)
        .arg("-C")
        .arg(&stage)
        .arg("manifest.json")
        .arg("config")
        .status()
        .unwrap()
        .success());
    assert_eq!(
        tar_link_entries(&archive).unwrap(),
        vec!["my link".to_string()]
    );
    let _ = std::fs::remove_dir_all(&root);
}
