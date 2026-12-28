//! Konteks rumah OOPBoT (`~/.oopbot`) untuk sesi RPC persistent (tahap B).
//!
//! Hanya empat file `.md` akar rumah yang dimuat — `AGENTS.md`,
//! `MEMORY.md`, `USER.md`, `IDENTITY.md` — masing-masing ber-cap dan
//! dengan cap gabungan, ditegakkan di sini (engine), bukan diharapkan
//! dari kedisiplinan file. Isi `memori/` TIDAK dimuat: ia dicari/dibaca
//! atas permintaan (recall tahap berikutnya), jadi rumah yang terlihat
//! tidak berubah jadi bloat konteks tiap turn. File yang terpotong
//! dinyatakan jujur di dalam konteksnya sendiri, lengkap dengan alamat
//! file penuhnya, supaya agen tahu ada yang belum ia lihat.
//!
//! Scope sengaja sempit: hanya rumah sendiri (config dir bernama
//! `.oopbot`, guard yang sama dengan seed tahap A). `AGENTS.md` folder
//! workspace asing tidak pernah dimuat dari sini, dan CLI lean tidak
//! memanggil loader ini sama sekali — profilnya hemat token.

use std::io::Read;
use std::path::Path;

/// File akar rumah yang dimuat, urut prioritas bila cap gabungan habis.
const HOME_CONTEXT_FILES: &[&str] = &["AGENTS.md", "MEMORY.md", "USER.md", "IDENTITY.md"];

/// Cap isi per file (karakter). Empat file × cap ini = cap gabungan,
/// jadi tidak ada file yang kelaparan karena file sebelumnya raksasa.
const MAX_CHARS_PER_FILE: usize = 4_000;

/// Cap gabungan isi keempat file (karakter, di luar label/penanda).
const MAX_CHARS_TOTAL: usize = 16_000;

/// Batas baca mentah per file: cukup untuk cap karakter terburuk
/// (4 byte/karakter UTF-8) plus ruang menentukan terpotong atau tidak,
/// tanpa pernah memuat file raksasa utuh ke memori.
const MAX_READ_BYTES: u64 = (MAX_CHARS_PER_FILE * 4 + 4) as u64;

/// Satu file rumah yang terbaca: isi terpotong ber-cap + fakta potongnya.
struct HomeFile {
    name: &'static str,
    shown: String,
    /// Total karakter file bila diketahui persis; `None` bila file lebih
    /// besar dari batas baca sehingga hitungan persisnya tidak diambil.
    total_chars: Option<usize>,
}

impl HomeFile {
    fn truncated(&self) -> bool {
        self.total_chars
            .is_none_or(|total| total > self.shown.chars().count())
    }
}

/// Baca satu file rumah ber-cap. `None` bila file tidak ada, bukan file
/// biasa, tidak terbaca, atau kosong — rumah setengah jadi bukan error.
fn read_home_file(home: &Path, name: &'static str, budget: usize) -> Option<HomeFile> {
    let path = home.join(name);
    if !path.is_file() {
        return None;
    }
    let mut raw = Vec::new();
    std::fs::File::open(&path)
        .ok()?
        .take(MAX_READ_BYTES)
        .read_to_end(&mut raw)
        .ok()?;
    let text = String::from_utf8_lossy(&raw);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Hitungan persis hanya bila seluruh file terbaca dalam batas baca;
    // selain itu penanda jujur cukup menyatakan terpotong tanpa angka
    // karangan.
    let total_chars = (raw.len() as u64 <= MAX_READ_BYTES - 4).then(|| trimmed.chars().count());
    let cap = MAX_CHARS_PER_FILE.min(budget);
    let shown: String = trimmed.chars().take(cap).collect();
    Some(HomeFile {
        name,
        shown,
        total_chars,
    })
}

/// Rakit seksi konteks rumah untuk ditempel ke system instruction RPC.
/// String kosong bila bukan rumah `.oopbot` atau tidak ada file terbaca,
/// sehingga pemanggil bisa menempel tanpa cabang khusus.
pub(super) fn load_home_context(config_dir: &Path) -> String {
    if config_dir.file_name().is_none_or(|name| name != ".oopbot") {
        return String::new();
    }
    let mut budget = MAX_CHARS_TOTAL;
    let mut sections = Vec::new();
    let mut omitted: Vec<&str> = Vec::new();
    for name in HOME_CONTEXT_FILES {
        if budget == 0 {
            if config_dir.join(name).is_file() {
                omitted.push(name);
            }
            continue;
        }
        let Some(file) = read_home_file(config_dir, name, budget) else {
            continue;
        };
        budget -= file.shown.chars().count();
        let mut section = format!("### ~/.oopbot/{}\n\n{}", file.name, file.shown);
        if file.truncated() {
            let shown = file.shown.chars().count();
            section.push_str(&match file.total_chars {
                Some(total) => format!(
                    "\n\n[truncated: showing first {shown} of {total} chars; \
                     read ~/.oopbot/{} for the rest]",
                    file.name
                ),
                None => format!(
                    "\n\n[truncated: showing first {shown} chars of a larger file; \
                     read ~/.oopbot/{} for the rest]",
                    file.name
                ),
            });
        }
        sections.push(section);
    }
    if sections.is_empty() && omitted.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "## OOPBoT home context (~/.oopbot)\n\n\
         Loaded from the user's own OOPBoT home at session start; the files \
         are the source of truth and the user's edits win. Only these root \
         files are loaded — `~/.oopbot/memori/` is not loaded wholesale; \
         search or read it on demand instead of assuming its contents.",
    );
    for section in sections {
        out.push_str("\n\n");
        out.push_str(&section);
    }
    if !omitted.is_empty() {
        out.push_str(&format!(
            "\n\n[omitted by the home-context cap: {}; read them on demand]",
            omitted.join(", ")
        ));
    }
    out
}

/// Tempel seksi rumah ke instruksi dasar; tanpa seksi, instruksi utuh.
pub(super) fn with_home_context(base: &str, config_dir: &Path) -> String {
    let home = load_home_context(config_dir);
    if home.is_empty() {
        base.to_string()
    } else {
        format!("{base}\n\n{home}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_home(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("oopbot-home-context-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let home = dir.join(".oopbot");
        std::fs::create_dir_all(&home).unwrap();
        home
    }

    #[test]
    fn loads_root_files_but_not_memori() {
        let home = temp_home("scope");
        std::fs::write(home.join("AGENTS.md"), "kerja di workspace").unwrap();
        std::fs::write(home.join("USER.md"), "Nama: Ahmad").unwrap();
        std::fs::create_dir_all(home.join("memori/harian")).unwrap();
        std::fs::write(home.join("memori/harian/2026-12-24.md"), "rahasia harian").unwrap();
        std::fs::write(home.join("README.md"), "peta rumah").unwrap();

        let ctx = load_home_context(&home);
        assert!(ctx.contains("kerja di workspace"), "{ctx}");
        assert!(ctx.contains("Nama: Ahmad"), "{ctx}");
        assert!(
            !ctx.contains("rahasia harian"),
            "memori/ ikut termuat: {ctx}"
        );
        assert!(!ctx.contains("peta rumah"), "README ikut termuat: {ctx}");
        assert!(ctx.contains("memori/` is not loaded"), "{ctx}");
    }

    #[test]
    fn giant_memory_is_capped_with_honest_marker() {
        let home = temp_home("giant");
        let giant = "z".repeat(50_000);
        std::fs::write(home.join("MEMORY.md"), &giant).unwrap();
        std::fs::write(home.join("USER.md"), "Nama: Ahmad").unwrap();

        let ctx = load_home_context(&home);
        // Cap per file ditegakkan engine: isi z tidak melebihi cap, ekor
        // file tidak bocor, dan file sesudahnya tidak kelaparan.
        assert_eq!(ctx.matches('z').count(), MAX_CHARS_PER_FILE, "{ctx:.200}");
        assert!(ctx.contains("[truncated:"), "{ctx:.200}");
        assert!(ctx.contains("read ~/.oopbot/MEMORY.md"), "{ctx:.200}");
        assert!(
            ctx.contains("Nama: Ahmad"),
            "USER.md kelaparan cap: {ctx:.200}"
        );
        assert!(
            ctx.chars().count() <= MAX_CHARS_TOTAL + 1_000,
            "seksi rumah melewati cap gabungan: {}",
            ctx.chars().count()
        );
    }

    #[test]
    fn truncation_marker_states_exact_total_when_known() {
        let home = temp_home("exact");
        std::fs::write(home.join("AGENTS.md"), "y".repeat(MAX_CHARS_PER_FILE + 500)).unwrap();

        let ctx = load_home_context(&home);
        assert!(
            ctx.contains(&format!(
                "showing first {MAX_CHARS_PER_FILE} of {} chars",
                MAX_CHARS_PER_FILE + 500
            )),
            "{ctx:.200}"
        );
    }

    #[test]
    fn custom_config_dir_and_missing_files_load_nothing() {
        let dir =
            std::env::temp_dir().join(format!("oopbot-home-context-custom-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("AGENTS.md"), "bukan rumah").unwrap();
        assert_eq!(load_home_context(&dir), "");

        let home = temp_home("empty");
        assert_eq!(load_home_context(&home), "");
        std::fs::write(home.join("USER.md"), "   \n").unwrap();
        assert_eq!(load_home_context(&home), "");
        assert_eq!(with_home_context("BASE", &home), "BASE");
    }

    #[test]
    fn rpc_session_loads_home_and_refresh_reflects_edits() {
        let home = temp_home("rpc");
        std::fs::write(home.join("USER.md"), "Nama: Ahmad").unwrap();
        let server =
            super::super::RpcServer::new_in_dir(home.clone(), None, None, Vec::new()).unwrap();
        let sys = server.agent.system_instruction();
        assert!(sys.contains("OOPBoT home context"), "{sys:.200}");
        assert!(sys.contains("Nama: Ahmad"), "{sys:.200}");

        // Falsifier plan: edit USER.md, sesi berikutnya mencerminkannya —
        // refresh yang sama dipanggil apply_loaded_session.
        std::fs::write(home.join("USER.md"), "Nama: Ahmad Fauzi").unwrap();
        server.refresh_home_context();
        let sys = server.agent.system_instruction();
        assert!(sys.contains("Nama: Ahmad Fauzi"), "{sys:.200}");
        assert!(
            !sys.contains("Nama: Ahmad\n"),
            "konteks lama menumpuk: {sys:.200}"
        );
    }

    #[test]
    fn rpc_home_session_registers_recall_get() {
        let home = temp_home("recall");
        let server =
            super::super::RpcServer::new_in_dir(home, None, None, Vec::new()).unwrap();
        assert!(
            server.agent.tool_names().contains(&"recall_get"),
            "RPC persistent berumah .oopbot wajib punya recall_get: {:?}",
            server.agent.tool_names()
        );
    }

    #[test]
    fn activated_skill_missing_receipt_and_dedup_revoked() {
        let home = temp_home("skill-hilang");
        let skill_dir = home.join("skills/hilang");
        std::fs::create_dir_all(&skill_dir).unwrap();
        let write = |dir: &std::path::Path| {
            std::fs::write(
                dir.join("SKILL.md"),
                "---\nname: hilang\ndescription: Skill uji hilang dari katalog\n---\nIsi skill hilang.\n",
            )
            .unwrap()
        };
        write(&skill_dir);
        let server =
            super::super::RpcServer::new_in_dir(home.clone(), None, None, Vec::new()).unwrap();
        let catalog = crate::common::skills::discover(&home, &home);
        let skill = catalog.skills[0].clone();
        let line = server.activate_skill(&skill, "slash").unwrap();
        assert!(line.contains("guard: skill aktif nama=hilang"), "{line}");
        assert!(server.agent.system_instruction().contains("Isi skill hilang."));
        // Lampiran menyatakan keadaan aktif eksplisit: badan polos
        // di bawah katalog ber-description sempit dinilai ulang
        // model sesudah compaction (falsifier v0.5.48).
        assert_eq!(
            server
                .agent
                .system_instruction()
                .matches(crate::common::skills::ACTIVE_SKILL_DECLARATION)
                .count(),
            1,
            "deklarasi sudah-aktif wajib menyertai lampiran tepat sekali"
        );
        // Dedup selama masih ada: tidak menggandakan isi, receipt
        // dedup yang sama dengan jalur tool (bukan diam).
        let dedup = server.activate_skill(&skill, "slash").unwrap();
        assert!(
            dedup.contains("guard: skill dedup nama=hilang sumber=rumah sebab=sudah-aktif"),
            "{dedup}"
        );
        assert_eq!(
            server.agent.system_instruction().matches("Isi skill hilang.").count(),
            1
        );

        // Skill hilang: refresh mencabut nama dedup + receipt hilang
        // sekali, isi keluar dari instruksi.
        std::fs::remove_dir_all(&skill_dir).unwrap();
        server.refresh_home_context();
        let missing = server.drain_skill_notices();
        assert_eq!(missing.len(), 1, "{missing:?}");
        assert!(
            missing[0].contains("guard: skill hilang nama=hilang sebab=tidak-di-katalog"),
            "{}",
            missing[0]
        );
        assert!(!server.agent.system_instruction().contains("Isi skill hilang."));
        server.refresh_home_context();
        assert!(server.drain_skill_notices().is_empty(), "receipt hilang tidak berulang");

        // Dedup sudah dicabut: skill yang kembali bisa diaktifkan lagi.
        std::fs::create_dir_all(&skill_dir).unwrap();
        write(&skill_dir);
        let line = server.activate_skill(&skill, "slash").unwrap();
        assert!(line.contains("guard: skill aktif nama=hilang"), "{line}");
        assert!(server.agent.system_instruction().contains("Isi skill hilang."));
    }

    #[test]
    fn invalid_skill_receipt_once_per_session_and_again_after_rebreak() {
        let home = temp_home("skill-invalid-receipt");
        let dir = home.join("skills/rusak-uji");
        std::fs::create_dir_all(&dir).unwrap();
        let broken = "---\nname: nama-lain\ndescription: Skill rusak uji\n---\nIsi.\n";
        std::fs::write(dir.join("SKILL.md"), broken).unwrap();
        let server =
            super::super::RpcServer::new_in_dir(home.clone(), None, None, Vec::new()).unwrap();
        // Refresh start mengantre receipt sebab; turn pertama
        // menampilkannya di timeline (drain), bukan hilang diam.
        let notices = server.drain_skill_notices();
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(
            notices[0].starts_with("guard: skill invalid nama=rusak-uji sebab="),
            "{}",
            notices[0]
        );
        assert!(notices[0].contains("name-tidak-cocok-nama-folder"), "{}", notices[0]);
        // Refresh berikutnya tidak mengulang receipt yang sama.
        server.refresh_home_context();
        assert!(server.drain_skill_notices().is_empty());
        // Diperbaiki lalu rusak lagi: dilaporkan lagi.
        std::fs::write(
            dir.join("SKILL.md"),
            "---\nname: rusak-uji\ndescription: Skill rusak uji\n---\nIsi.\n",
        )
        .unwrap();
        server.refresh_home_context();
        assert!(server.drain_skill_notices().is_empty());
        std::fs::write(dir.join("SKILL.md"), broken).unwrap();
        server.refresh_home_context();
        assert_eq!(server.drain_skill_notices().len(), 1);
    }

    #[test]
    fn same_session_reload_keeps_activated_skill_body() {
        let home = temp_home("skill-compaction-reload");
        let dir = home.join("skills/tahan");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            "---\nname: tahan\ndescription: Skill uji tahan compaction\n---\nIsi skill tahan.\n",
        )
        .unwrap();
        let server =
            super::super::RpcServer::new_in_dir(home.clone(), None, None, Vec::new()).unwrap();
        let catalog = crate::common::skills::discover(&home, &home);
        let skill = catalog.skills[0].clone();
        assert!(server.activate_skill(&skill, "slash").is_some());
        let session_id = server
            .mutable
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .session_id
            .clone();
        // Muat ulang sesi yang sama (jalur compaction): aktivasi
        // tidak dibersihkan, badan tetap terlampir sesudah refresh,
        // dedup tetap jujur karena isinya memang ada.
        assert!(!server.clear_skill_state_if_session_changed(&session_id));
        server.refresh_home_context();
        assert!(server.agent.system_instruction().contains("Isi skill tahan."));
        let dedup = server.activate_skill(&skill, "slash").unwrap();
        assert!(dedup.contains("guard: skill dedup nama=tahan"), "{dedup}");
        // Sesi berbeda tetap membersihkan.
        assert!(server.clear_skill_state_if_session_changed("sesi-lain"));
        server.refresh_home_context();
        assert!(!server.agent.system_instruction().contains("Isi skill tahan."));
        let line = server.activate_skill(&skill, "slash").unwrap();
        assert!(line.contains("guard: skill aktif nama=tahan"), "{line}");
    }

    #[test]
    fn session_switch_clears_activated_skill_dedup() {
        let home = temp_home("skill-pindah-sesi");
        let skill_dir = home.join("skills/pindah");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: pindah\ndescription: Skill uji pindah sesi\n---\nIsi skill pindah.\n",
        )
        .unwrap();
        let server =
            super::super::RpcServer::new_in_dir(home.clone(), None, None, Vec::new()).unwrap();
        let catalog = crate::common::skills::discover(&home, &home);
        let skill = catalog.skills[0].clone();
        assert!(server.activate_skill(&skill, "slash").is_some());
        assert!(server.agent.system_instruction().contains("Isi skill pindah."));
        // Sesi baru lewat apply_loaded_session: set dedup bersih, isi
        // sesi lama tidak bocor, aktivasi ulang bukan dedup.
        server.handle_new_session_command("cmd_skill_new", None);
        assert!(!server.agent.system_instruction().contains("Isi skill pindah."));
        let line = server.activate_skill(&skill, "slash").unwrap();
        assert!(line.contains("guard: skill aktif nama=pindah"), "{line}");
        assert!(server.agent.system_instruction().contains("Isi skill pindah."));
    }

    #[test]
    fn active_skill_system_attachment_total_capped() {
        let home = temp_home("skill-cap-total");
        for name in ["satu", "dua", "tiga"] {
            let dir = home.join(format!("skills/{name}"));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("SKILL.md"),
                format!(
                    "---\nname: {name}\ndescription: Skill uji cap {name}\n---\n{}\n",
                    "x".repeat(16_000)
                ),
            )
            .unwrap();
        }
        let server =
            super::super::RpcServer::new_in_dir(home.clone(), None, None, Vec::new()).unwrap();
        let catalog = crate::common::skills::discover(&home, &home);
        assert_eq!(catalog.skills.len(), 3);
        for skill in &catalog.skills {
            assert!(server.activate_skill(skill, "slash").is_some());
        }
        let sys = server.agent.system_instruction();
        // Lampiran skill <=32.000 byte; basis+katalog+rumah di atasnya
        // jauh di bawah sisa 15.000 badan ketiga yang tak terlampir utuh.
        assert!(sys.len() < 40_000, "instruksi {} byte", sys.len());
        assert!(
            sys.contains("cap total 32000 byte lampiran skill"),
            "penanda omitted cap wajib ada"
        );
        // Skill yang tidak terlampir karena cap: dedup dicabut,
        // aktivasi ulang dijawab receipt cap (bisa dicoba lagi),
        // bukan dedup sudah-aktif di atas badan yang tidak ada.
        let third = catalog.skills.iter().find(|s| s.name == "tiga").unwrap();
        let line = server.activate_skill(third, "slash").unwrap();
        assert!(
            line.contains("guard: skill hilang nama=tiga sebab=cap-lampiran"),
            "{line}"
        );
    }

    #[test]
    fn same_session_reload_missing_skill_notice_queued_once() {
        let home = temp_home("skill-reload-hilang");
        let dir = home.join("skills/muat-ulang");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            "---\nname: muat-ulang\ndescription: Skill uji reload hilang\n---\nIsi muat ulang.\n",
        )
        .unwrap();
        let server =
            super::super::RpcServer::new_in_dir(home.clone(), None, None, Vec::new()).unwrap();
        // Sesi nyata berfile, lalu aktivasi di sesi itu.
        server.handle_new_session_command("cmd_reload_new", None);
        let catalog = crate::common::skills::discover(&home, &home);
        let skill = catalog.skills[0].clone();
        assert!(server.activate_skill(&skill, "slash").is_some());
        assert!(server.drain_skill_notices().is_empty());
        // Skill dihapus, app memuat ulang sesi yang SAMA: refresh di
        // apply_loaded_session mencabut dedup — receipt hilang wajib
        // terantre untuk timeline, bukan hanya guard.log.
        std::fs::remove_dir_all(&dir).unwrap();
        let session_file = server
            .mutable
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .session_file
            .clone();
        server.handle_switch_session_command("cmd_reload_same", &session_file.to_string_lossy());
        let notices = server.drain_skill_notices();
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(
            notices[0].contains("guard: skill hilang nama=muat-ulang sebab=tidak-di-katalog"),
            "{}",
            notices[0]
        );
        assert!(!server.agent.system_instruction().contains("Isi muat ulang."));
        // Tanpa duplikat: drain/refresh berikutnya kosong.
        assert!(server.drain_skill_notices().is_empty());
        server.refresh_home_context();
        assert!(server.drain_skill_notices().is_empty());
    }

    #[test]
    fn pending_missing_notice_survives_session_switch_drained_once() {
        let home = temp_home("skill-reload-pindah-hilang");
        let dir = home.join("skills/antre-pindah");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            "---\nname: antre-pindah\ndescription: Skill uji antre pindah sesi\n---\nIsi antre pindah.\n",
        )
        .unwrap();
        let server =
            super::super::RpcServer::new_in_dir(home.clone(), None, None, Vec::new()).unwrap();
        server.handle_new_session_command("cmd_antre_new", None);
        let catalog = crate::common::skills::discover(&home, &home);
        let skill = catalog.skills[0].clone();
        assert!(server.activate_skill(&skill, "slash").is_some());
        assert!(server.drain_skill_notices().is_empty());
        // Skill hilang, reload sesi SAMA mengantre receipt hilang
        // (permukaan switch tidak men-drain). Belum ditampilkan.
        std::fs::remove_dir_all(&dir).unwrap();
        let session_file = server
            .mutable
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .session_file
            .clone();
        server.handle_switch_session_command("cmd_antre_reload", &session_file.to_string_lossy());
        // Pindah sesi sebelum turn/compaction men-drain: pending
        // missing tidak boleh dibuang jadi hanya-file guard.log.
        server.handle_new_session_command("cmd_antre_pindah", None);
        let notices = server.drain_skill_notices();
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(
            notices[0].contains("guard: skill hilang nama=antre-pindah sebab=tidak-di-katalog"),
            "{}",
            notices[0]
        );
        // Tepat sekali: drain/refresh berikutnya kosong.
        assert!(server.drain_skill_notices().is_empty());
        server.refresh_home_context();
        assert!(server.drain_skill_notices().is_empty());
    }

    #[test]
    fn activating_other_skill_queues_revoked_skill_notice_once() {
        let home = temp_home("skill-aktivasi-lain-hilang");
        for name in ["alpha", "beta"] {
            let dir = home.join(format!("skills/{name}"));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("SKILL.md"),
                format!(
                    "---\nname: {name}\ndescription: Skill uji {name}\n---\nIsi {name}.\n"
                ),
            )
            .unwrap();
        }
        let server =
            super::super::RpcServer::new_in_dir(home.clone(), None, None, Vec::new()).unwrap();
        let catalog = crate::common::skills::discover(&home, &home);
        let alpha = catalog
            .skills
            .iter()
            .find(|s| s.name == "alpha")
            .unwrap()
            .clone();
        let beta = catalog
            .skills
            .iter()
            .find(|s| s.name == "beta")
            .unwrap()
            .clone();
        assert!(server.activate_skill(&alpha, "slash").is_some());
        assert!(server.drain_skill_notices().is_empty());
        // Alpha hilang; aktivasi beta memicu refresh yang mencabut
        // alpha. Return aktivasi hanya baris beta — baris hilang
        // alpha wajib terantre, bukan dibuang hanya-file.
        std::fs::remove_dir_all(home.join("skills/alpha")).unwrap();
        let line = server.activate_skill(&beta, "slash").unwrap();
        assert!(line.contains("guard: skill aktif nama=beta"), "{line}");
        let notices = server.drain_skill_notices();
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(
            notices[0].contains("guard: skill hilang nama=alpha sebab=tidak-di-katalog"),
            "{}",
            notices[0]
        );
        assert!(server.agent.system_instruction().contains("Isi beta."));
        assert!(!server.agent.system_instruction().contains("Isi alpha."));
        // Tanpa duplikat di drain/refresh berikutnya.
        assert!(server.drain_skill_notices().is_empty());
        server.refresh_home_context();
        assert!(server.drain_skill_notices().is_empty());
    }

    #[test]
    fn activation_returns_missing_line_not_pending_invalid_line() {
        let home = temp_home("skill-aktivasi-needle");
        let dir = home.join("skills/gamma");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"),
            "---\nname: gamma\ndescription: Skill uji gamma\n---\nIsi gamma.\n").unwrap();
        let server =
            super::super::RpcServer::new_in_dir(home.clone(), None, None, Vec::new()).unwrap();
        let catalog = crate::common::skills::discover(&home, &home);
        let gamma = catalog.skills[0].clone();
        assert!(server.activate_skill(&gamma, "slash").is_some());
        assert!(server.drain_skill_notices().is_empty());
        // Gamma rusak: refresh mengantre baris invalid DAN baris hilang
        // untuk nama yang sama. Aktivasi ulang wajib mengembalikan
        // baris hilang, bukan invalid yang terantre lebih dulu; baris
        // invalid tetap untuk drain berikutnya.
        std::fs::write(dir.join("SKILL.md"),
            "---\nname: nama-lain\ndescription: Skill uji gamma\n---\nIsi gamma.\n").unwrap();
        let line = server.activate_skill(&gamma, "slash").unwrap();
        assert!(line.starts_with("guard: skill hilang nama=gamma sebab="), "{line}");
        let notices = server.drain_skill_notices();
        assert_eq!(notices.len(), 1, "{notices:?}");
        let invalid = &notices[0];
        assert!(invalid.starts_with("guard: skill invalid nama=gamma sebab="), "{invalid}");
        assert!(server.drain_skill_notices().is_empty());
    }

    #[test]
    fn invalid_cleaning_collision_both_reported() {
        let home = temp_home("skill-invalid-tabrakan");
        // Dua folder invalid yang label bersihnya sama persis (spasi
        // vs strip) dengan sebab yang sama: identitas mentah + sidik
        // membedakan, keduanya dilaporkan sekali.
        for folder in ["rusak uji", "rusak-uji"] {
            std::fs::create_dir_all(home.join("skills").join(folder)).unwrap();
        }
        let server =
            super::super::RpcServer::new_in_dir(home.clone(), None, None, Vec::new()).unwrap();
        let notices = server.drain_skill_notices();
        assert_eq!(notices.len(), 2, "{notices:?}");
        assert!(notices.iter().all(|n| {
            n.starts_with("guard: skill invalid nama=rusak-uji sebab=")
        }));
        assert_ne!(notices[0], notices[1], "sidik wajib membedakan");
        server.refresh_home_context();
        assert!(server.drain_skill_notices().is_empty());
    }
}
