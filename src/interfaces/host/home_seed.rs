//! Seed rumah OOPBoT (`~/.oopbot`) saat engine host pertama terjangkau.
//!
//! Rumah ini sudah lama jadi config dir engine (entri mesinnya di
//! `system/`); seed hanya menambahkan perabot
//! yang terlihat user — `workspace/`, `memori/`, dan file `.md` akar —
//! secara create-if-absent: file yang sudah ada, termasuk editan user,
//! tidak pernah ditimpa, dan seed ulang adalah no-op. Kegagalan sebagian
//! (izin, disk) dibiarkan: host berikutnya mencoba lagi, app tidak terkunci.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

/// Folder rumah yang dibuat bila belum ada, relatif terhadap config dir.
const SEED_DIRS: &[&str] = &[
    "workspace",
    "workspace/files",
    "memori",
    "memori/harian",
    "memori/orang",
    "memori/grup",
    "memori/topik",
    "data",
    "data/results",
    "data/log",
];

/// File seed (path relatif, isi): hanya ditulis bila belum ada sama sekali.
const SEED_FILES: &[(&str, &str)] = &[
    ("README.md", README),
    ("AGENTS.md", AGENTS),
    ("MEMORY.md", MEMORY),
    ("USER.md", USER),
    ("IDENTITY.md", IDENTITY),
    ("memori/README.md", MEMORI_README),
    ("memori/orang/INDEX.md", ORANG_INDEX),
    ("memori/grup/INDEX.md", GRUP_INDEX),
    ("memori/topik/INDEX.md", TOPIK_INDEX),
    ("data/README.md", DATA_README),
];

/// Seed `config_dir` bila ia memang rumah `.oopbot`; config dir kustom
/// (tes, eksperimen) tidak disentuh. Best-effort: error per item diabaikan
/// supaya seed yang gagal sebagian aman diulang host berikutnya.
pub(super) fn seed_oopbot_home(config_dir: &Path) {
    if config_dir.file_name().is_none_or(|name| name != ".oopbot") {
        return;
    }
    for dir in SEED_DIRS {
        let _ = std::fs::create_dir_all(config_dir.join(dir));
    }
    for (rel, contents) in SEED_FILES {
        let path = config_dir.join(rel);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // create_new: yang sudah ada — editan user termasuk — tidak ditimpa,
        // dan dua host yang seed bersamaan tidak saling menginjak.
        if let Ok(mut file) = OpenOptions::new().write(true).create_new(true).open(&path) {
            let _ = file.write_all(contents.as_bytes());
        }
    }
}

const README: &str = "\
# Rumah OOPBoT (`~/.oopbot`)

Folder ini rumah OOPBoT di Termux: yang OOPBoT simpan tentang dan untukmu
tinggal di sini sebagai file biasa yang bisa kamu buka, edit, backup, dan
hapus sendiri. Menghapus aplikasi tidak menghapus folder ini; menghapus
OOPBoT tuntas berarti menghapus folder ini manual.

## Milikmu (tidak pernah ditimpa update/seed)

- `workspace/` — meja kerja agen; chat baru dari entri OOPBoT mulai di
  sini, hasil kerja mendarat di sini, bukan mengotori home Termux.
- `memori/` — memori jangka panjang agen, file sumber kebenaran.
- `AGENTS.md`, `MEMORY.md`, `USER.md`, `IDENTITY.md` — instruksi, indeks
  memori, profilmu, dan persona agen. Edit bebas; editanmu yang menang.

## Milik sistem

- `data/` — hasil/log/indeks turunan agen (lihat `data/README.md`).
- `system/` — file mesin engine (auth, settings, models, sesi,
  engines, extensions) tinggal di sini; disembunyikan dari Explorer
  dan tidak bisa dibaca/diedit agen, kelola lewat permukaan aplikasi
  sendiri. Jangan dibagikan atau di-commit — isinya kredensial dan
  riwayat chatmu.
";

const AGENTS: &str = "\
# AGENTS.md

Instruksi kerja agen di rumah ini. Tulis cara kerja yang kamu mau; agen
membacanya sebagai kontrak, bukan saran.

- Bekerja di `workspace/`; jangan mengotori home Termux.
- Memori jangka panjang tinggal di `memori/`; `MEMORY.md` hanya indeksnya.
- File milik user tidak ditimpa tanpa kata user.
";

const MEMORY: &str = "\
# MEMORY.md

Indeks memori terkurasi, ringkas. Detailnya di `memori/` — file ini hanya
peta, bukan seluruh memori.

## Tentang user

_(belum ada — terisi dari percakapan, bukan tebakan)_

## Detail

- `memori/harian/` — catatan per tanggal
- `memori/orang/` — satu file per orang
- `memori/grup/` — satu file per grup
- `memori/topik/` — pengetahuan proyek/topik
";

const USER: &str = "\
# USER.md

Profil user, diisi dari percakapan — bukan ditebak.

- Nama:
- Panggilan:
- Zona waktu:
- Catatan:
";

const IDENTITY: &str = "\
# IDENTITY.md

Persona agen di rumah ini.

- Nama: OOPBoT
- Peran: agen persisten pribadi di HP user
- Gaya: langsung, ringkas, membuktikan sebelum mengklaim
";

const MEMORI_README: &str = "\
# memori/

Memori jangka panjang agen sebagai file Markdown biasa. Menghapus baris
atau file di sini menghapus memori itu; tidak ada salinan tersembunyi yang
menghidupkannya lagi.

- `harian/YYYY-MM-DD.md` — catatan per tanggal
- `orang/<nama>.md` — satu file per orang, terdaftar di `orang/INDEX.md`
- `grup/<nama>.md` — satu file per grup, terdaftar di `grup/INDEX.md`
- `topik/<topik>.md` — pengetahuan proyek/topik, di `topik/INDEX.md`

Tulis dengan provenance: dari percakapan/run mana, kapan.
";

const ORANG_INDEX: &str = "# Orang\n\n_(belum ada)_\n";
const GRUP_INDEX: &str = "# Grup\n\n_(belum ada)_\n";
const TOPIK_INDEX: &str = "# Topik\n\n_(belum ada)_\n";

const DATA_README: &str = "\
# data/

Milik sistem: terlihat supaya transparan, jangan edit manual.

- `results/` — blob hasil tool yang disimpan beralamat (receipt);
  terlihat untukmu di Explorer, agen hanya membacanya lewat
  `recall_get` ber-scope chat-nya.
- `log/` — arsip event/log agen.
- Indeks turunan (mis. `index.db`) aman dihapus; dibangun ulang dari
  sumbernya.
";

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "oopbot-home-seed-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let home = dir.join(".oopbot");
        std::fs::create_dir_all(&home).unwrap();
        home
    }

    #[test]
    fn seed_creates_home_and_second_seed_changes_nothing() {
        let home = temp_home("twice");
        // Rumah lama: engines yang sudah ada harus utuh.
        std::fs::create_dir_all(home.join("engines/x")).unwrap();
        std::fs::write(home.join("engines/x/manifest.json"), "{}").unwrap();

        seed_oopbot_home(&home);
        for dir in SEED_DIRS {
            assert!(home.join(dir).is_dir(), "missing dir {dir}");
        }
        for (rel, contents) in SEED_FILES {
            assert_eq!(std::fs::read_to_string(home.join(rel)).unwrap(), *contents);
        }
        assert_eq!(
            std::fs::read_to_string(home.join("engines/x/manifest.json")).unwrap(),
            "{}"
        );

        // Editan user + seed ulang = editan utuh, nol perubahan.
        std::fs::write(home.join("AGENTS.md"), "aturan saya").unwrap();
        seed_oopbot_home(&home);
        assert_eq!(
            std::fs::read_to_string(home.join("AGENTS.md")).unwrap(),
            "aturan saya"
        );
        let _ = std::fs::remove_dir_all(home.parent().unwrap());
    }

    #[test]
    fn custom_config_dir_is_not_seeded() {
        let dir = std::env::temp_dir().join(format!("oopbot-home-seed-custom-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        seed_oopbot_home(&dir);
        assert!(!dir.join("workspace").exists());
        assert!(!dir.join("README.md").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
