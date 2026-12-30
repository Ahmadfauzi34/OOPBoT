use super::*;
use std::path::PathBuf;

fn root(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "oopbot_staging_hold_{}_{}_{}", name, std::process::id(), nanos));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".oopbot")).unwrap();
    dir
}

fn write(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap(); }

fn sweep(config: &Path) -> Vec<String> {
    sweep_receipts(config, std::time::Duration::from_secs(3600)) }

#[test]
fn sole_auth_held_exact_path_then_healthy_active_sweeps() {
    let root = root("sole");
    let config = root.join(".oopbot");
    let old = root.join(".oopbot.old-1-2147483647-3");
    write(&old.join("system/auth.json"), "{\"g\":{\"apiKey\":\"k\"}}");
    let receipts = sweep(&config);
    assert!(old.exists());
    assert_eq!(receipts, vec![format!(
        "guard: staging ditahan sebab=salinan-kredensial-satu-satunya path={}",
        old.display())]);
    assert_eq!(sweep(&config), receipts, "sapuan ulang menulis lagi");
    write(&config.join("system/auth.json"), "{corrupt");
    assert!(sweep(&config)[0].contains("sebab=padanan-aktif-korup"));
    write(&config.join("system/auth.json"),
          "{\"g\":{\"scannedKeyFingerprint\":\"abc\"}}" );
    assert!(sweep(&config)[0].contains("salinan-kredensial-satu-satunya"));
    assert!(old.exists());
    write(&config.join("system/auth.json"), "{\"g\":{\"apiKey\":\"baru\"}}");
    assert_eq!(sweep(&config),
               vec!["guard: staging backup basi disapu jumlah=1"]);
    assert!(!old.exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn restore_models_env_held_staging_shapes_and_clean_old_swept() {
    let root = root("shapes");
    let config = root.join(".oopbot");
    let held = [
        root.join(".oopbot.restore-1-2147483647-3"),
        root.join(".oopbot.old-2-2147483647-3"),
        root.join(".oopbot.old-3-2147483647-3"),
    ];
    write(&held[0].join("system/auth.json"), "{\"g\":{\"apiKey\":\"k\"}}");
    write(&held[1].join("models.json"),
          "{\"providers\":{\"g\":{\"apiKey\":\"legacy\"}}}");
    write(&held[2].join("system/.env"), "GEMINI_API_KEY=k\n");
    // Aktif hanya komentar + nilai kosong berkomentar:
    // bukan sehat, old .env tetap tertahan (M1).
    write(&config.join("system/.env"),
          "#GEMINI_API_KEY=k\nGEMINI_API_KEY= # lama\n");
    let swept = [
        root.join(".staging-2147483647-1"),
        root.join(".x.tar.gz.partial-2147483647"),
        root.join(".oopbot.old-4-2147483647-3"),
        root.join(".oopbot.old-5-2147483647-3"), // berkas, bukan dir
    ];
    write(&swept[0].join("system/auth.json"), "{\"g\":{\"apiKey\":\"k\"}}");
    write(&swept[1].join("auth.json"), "{\"g\":{\"apiKey\":\"k\"}}");
    write(&swept[2].join("system/settings.json"), "{}");
    write(&swept[3], "bukan direktori");
    let receipts = sweep(&config);
    assert!(held.iter().all(|p| p.exists()));
    assert!(swept.iter().all(|p| !p.exists()));
    assert!(receipts.contains(
        &"guard: staging backup basi disapu jumlah=4".to_string()));
    assert_eq!(receipts.iter().filter(|l| l.contains("ditahan")).count(), 3);
    // type-only di wadah auth bukan sehat; auth.apiKey
    // bentuk reader nyata sehat -> old auth tersapu (M2),
    // .env aktif nyata membebaskan old .env (kontrol M1).
    write(&config.join("system/auth.json"),
          "{\"g\":{\"auth\":{\"type\":\"oauth\"}}}" );
    sweep(&config);
    assert!(held[0].exists());
    write(&config.join("system/auth.json"),
          "{\"g\":{\"auth\":{\"apiKey\":\"k\"}}}" );
    write(&config.join("system/.env"), "GEMINI_API_KEY=nyata\n");
    sweep(&config);
    // Lintas 6 jalur: aktif auth provider g juga menutup
    // kandidat models legacy provider g yang sama.
    assert!(held.iter().all(|p| !p.exists()));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn per_provider_health_and_empty_candidate_not_held() {
    let root = root("provider");
    let config = root.join(".oopbot");
    // Aktif provider B tidak membebaskan kandidat A (#62).
    let old = root.join(".oopbot.old-1-2147483647-3");
    write(&old.join("system/auth.json"),
          "{\"a\":{\"apiKey\":\"ka\"},\"b\":{\"apiKey\":\"kb\"}}");
    write(&config.join("system/auth.json"), "{\"b\":{\"apiKey\":\"baru\"}}");
    sweep(&config);
    assert!(old.exists(), "provider a satu-satunya tertahan");
    write(&config.join("system/auth.json"),
          "{\"a\":{\"apiKey\":\"x\"},\"b\":{\"apiKey\":\"y\"}}");
    sweep(&config);
    assert!(!old.exists(), "kedua provider aktif: tersapu");
    // Kandidat kosong tidak ditahan; korup ditahan —
    // isinya tak terbukti tanpa kunci terbaca manusia.
    let empty = root.join(".oopbot.old-2-2147483647-3");
    write(&empty.join("system/auth.json"), "");
    let corrupt = root.join(".oopbot.restore-3-2147483647-3");
    write(&corrupt.join("system/auth.json"), "{rusak \"apiKey\":\"k\"");
    let env_old = root.join(".oopbot.old-4-2147483647-3");
    write(&env_old.join("system/.env"), "GEMINI_API_KEY=k\n");
    write(&config.join("system/.env"), "OPENAI_API_KEY=k\n");
    let receipts = sweep(&config);
    assert!(!empty.exists());
    assert!(corrupt.exists(), "kandidat korup tertahan");
    assert!(receipts.iter().any(|l| l.contains("sebab=kandidat-korup")));
    assert!(env_old.exists(), "variabel .env beda tertahan");
    write(&config.join("system/.env"), "GEMINI_API_KEY=baru\n");
    sweep(&config);
    assert!(!env_old.exists() && corrupt.exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn cross_path_union_and_fake_healthy_active_not_freeing() {
    let root = root("lintas");
    let config = root.join(".oopbot");
    // Kandidat tersebar 3 jalur; aktif menutupnya dari
    // jalur lain: auth a <- models aktif, models b <-
    // auth root aktif, system/.env <- .env root aktif.
    let old = root.join(".oopbot.old-1-2147483647-3");
    write(&old.join("system/auth.json"), "{\"a\":{\"apiKey\":\"ka\"}}");
    write(&old.join("system/models.json"),
          "{\"providers\":{\"b\":{\"apiKey\":\"kb\"}}}");
    write(&old.join("system/.env"), "GEMINI_API_KEY=k\n");
    write(&config.join("system/models.json"),
          "{\"providers\":{\"a\":{\"apiKey\":\"baru\"}}}");
    write(&config.join("auth.json"), "{\"b\":{\"apiKey\":\"baru\"}}");
    sweep(&config);
    assert!(old.exists(), ".env belum tertutup: tertahan");
    write(&config.join(".env"), "GEMINI_API_KEY=baru\n");
    sweep(&config);
    assert!(!old.exists(), "union lintas 6 jalur membebaskan");
    // Sehat-palsu aktif tidak membebaskan kandidat a:
    // auth string oauth, refresh-only, scanned-only,
    // models tanpa wadah providers, placeholder.
    let held = root.join(".oopbot.old-2-2147483647-3");
    write(&held.join("system/auth.json"), "{\"a\":{\"apiKey\":\"ka\"}}");
    for fake in [
        ("system/auth.json", "{\"a\":{\"auth\":\"oauth\"}}"),
        ("system/auth.json", "{\"a\":{\"refreshToken\":\"r\"}}"),
        ("system/auth.json", "{\"a\":{\"scannedApiKey\":\"k\"}}"),
        ("system/auth.json", "{\"a\":{\"apiKey\":\"changeme\"}}"),
        ("system/models.json", "{\"a\":{\"apiKey\":\"k\"}}"),
    ] {
        let _ = std::fs::remove_file(config.join("system/models.json"));
        let _ = std::fs::remove_file(config.join("auth.json"));
        write(&config.join(fake.0), fake.1);
        sweep(&config);
        assert!(held.exists(), "sehat-palsu {} tidak membebaskan", fake.1);
    }
    // .env aktif dotenvy: kemunculan pertama menang —
    // kosong-dulu nilai efektif kosong, bukan sehat.
    let env_held = root.join(".oopbot.old-3-2147483647-3");
    write(&env_held.join(".env"), "GEMINI_API_KEY=k\n");
    write(&config.join(".env"), "GEMINI_API_KEY=\nGEMINI_API_KEY=nyata\n");
    sweep(&config);
    assert!(env_held.exists(), "kosong-dulu bukan sehat");
    write(&config.join(".env"), "GEMINI_API_KEY=nyata\nGEMINI_API_KEY=\n");
    sweep(&config);
    assert!(!env_held.exists(), "berisi-dulu sehat");
    // Models campuran: kunci tingkat atas di samping
    // providers menuntut padanan tanpa wadah aktif.
    let mixed = root.join(".oopbot.old-5-2147483647-3");
    write(&mixed.join("system/models.json"),
          "{\"providers\":{\"a\":{\"apiKey\":\"ka\"}},\"apiKey\":\"rootkey\"}");
    write(&config.join("system/models.json"),
          "{\"providers\":{\"a\":{\"apiKey\":\"baru\"}}}" );
    sweep(&config);
    assert!(mixed.exists(), "rootkey campuran satu-satunya tertahan");
    write(&config.join("system/models.json"),
          "{\"providers\":{\"a\":{\"apiKey\":\"baru\"}},\"apiKey\":\"rootbaru\"}");
    sweep(&config);
    assert!(!mixed.exists(), "aktif ber-root membebaskan");
    // Kandidat pola lebar (myToken/clientSecret/jamak)
    // menahan walau aktif provider lain sehat.
    let broad = root.join(".oopbot.old-4-2147483647-3");
    write(&broad.join("system/auth.json"),
          "{\"c\":{\"myToken\":\"k\"},\"d\":{\"clientSecret\":\"k\"}}");
    write(&config.join("system/auth.json"), "{\"c\":{\"apiKey\":\"baru\"}}");
    sweep(&config);
    assert!(broad.exists(), "provider d pola lebar tertahan");
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn active_symlink_to_candidate_is_not_healthy() {
    let root = root("symlink");
    let config = root.join(".oopbot");
    let old = root.join(".oopbot.old-1-2147483647-3");
    write(&old.join("system/auth.json"), "{\"a\":{\"apiKey\":\"ka\"}}");
    std::fs::create_dir_all(config.join("system")).unwrap();
    std::os::unix::fs::symlink(
        old.join("system/auth.json"), config.join("system/auth.json"))
        .unwrap();
    let receipts = sweep(&config);
    assert!(old.exists(), "symlink aktif ke kandidat bukan sehat");
    assert!(receipts.iter().any(|l| l.contains("padanan-aktif-korup")));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn hold_surface_durable_and_delete_failure_receipt() {
    let root = root("surface");
    let config = root.join(".oopbot");
    let old = root.join(".oopbot.old-1-2147483647-3");
    write(&old.join("system/auth.json"), "{\"a\":{\"apiKey\":\"k\"}}");
    sweep(&config);
    let surface = config.join("data/log/staging-hold.txt");
    let body = std::fs::read_to_string(&surface).unwrap();
    assert!(body.contains(&format!(
        "sebab=salinan-kredensial-satu-satunya path={}", old.display())));
    // Pembaca daftar backup melihat baris yang sama.
    assert_eq!(held_surface_lines(&config), vec![format!(
        "sebab=salinan-kredensial-satu-satunya path={}", old.display())]);
    write(&config.join("system/auth.json"), "{\"a\":{\"apiKey\":\"baru\"}}");
    sweep(&config);
    assert!(!old.exists() && !surface.exists(),
            "terlepas: permukaan ikut hilang");
    assert!(held_surface_lines(&config).is_empty());
    // Gagal hapus ber-receipt (root melewati izin: sel
    // hanya dinilai bila entri benar-benar bertahan).
    let stuck = root.join(".staging-2147483647-9");
    write(&stuck.join("x"), "y");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            &root, std::fs::Permissions::from_mode(0o500)).unwrap();
        let receipts = sweep(&config);
        std::fs::set_permissions(
            &root, std::fs::Permissions::from_mode(0o700)).unwrap();
        if stuck.exists() {
            assert!(receipts.iter().any(|l| l.contains(
                "guard: staging gagal-hapus path=")
                && l.contains(" sisa=ada ")), "{receipts:?}");
        }
    }
    // Enumerasi gagal: permukaan lama dipertahankan +
    // receipt, bukan dihapus seolah tak ada tertahan.
    // (root melewati izin: sel hanya dinilai bila folder
    // benar-benar tak terbaca.)
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        write(&surface, "sebab=lama path=/tetap\n");
        let backups = backups_dir(&config);
        std::fs::create_dir_all(&backups).unwrap();
        std::fs::set_permissions(
            &backups, std::fs::Permissions::from_mode(0o000)).unwrap();
        let unreadable = std::fs::read_dir(&backups).is_err();
        let receipts = sweep(&config);
        std::fs::set_permissions(
            &backups, std::fs::Permissions::from_mode(0o700)).unwrap();
        if unreadable {
            assert_eq!(std::fs::read_to_string(&surface).unwrap(),
                       "sebab=lama path=/tetap\n");
            assert!(receipts.iter().any(|l| l.contains(
                "permukaan-retensi-gagal sebab=enumerasi")), "{receipts:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}
