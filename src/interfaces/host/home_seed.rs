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
    ensure_agents_standard(config_dir);
}

/// Penanda blok standar perilaku A-D (tahap 2 rumah lama).
const STANDARD_MARKER: &str = "<!-- oopbot:standar-perilaku v1 -->";
/// Cap konteks rumah per file; blok yang mendarat di luar cap tidak
/// pernah terbaca agen, jadi append yang melewatinya tidak dilakukan.
const AGENTS_CONTEXT_CAP: usize = 4_000;

/// Rumah lama (seed sebelum standar A-D): append blok standar
/// berpenanda sekali, editan user utuh di atasnya. Idempoten:
/// penanda atau judul A-D yang sudah ada = tidak disentuh.
/// AGENTS.md yang sudah besar sehingga bloknya jatuh di luar cap
/// konteks 4.000 karakter TIDAK di-append — standar yang tak
/// terbaca lebih buruk daripada dinyatakan belum terpasang;
/// user bisa memangkas/memindah isi lalu seed berikutnya memasang.
/// Symlink/bukan file reguler tidak diikuti.
fn ensure_agents_standard(config_dir: &Path) {
    let path = config_dir.join("AGENTS.md");
    let Ok(meta) = std::fs::symlink_metadata(&path) else {
        return;
    };
    if !meta.is_file() {
        return;
    }
    let Ok(existing) = std::fs::read_to_string(&path) else {
        return;
    };
    if existing.contains(STANDARD_MARKER) || existing.contains("## A. Memori") {
        return;
    }
    let body = AGENTS.strip_prefix("# AGENTS.md\n").unwrap_or(AGENTS);
    let block = format!("\n\n{body}"); // body diawali STANDARD_MARKER
    if existing.chars().count() + block.chars().count() > AGENTS_CONTEXT_CAP {
        return;
    }
    if let Ok(mut file) = OpenOptions::new().append(true).open(&path) {
        let _ = file.write_all(block.as_bytes());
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
<!-- oopbot:standar-perilaku v1 -->

Kontrak kerja agen di rumah ini. Bekerja di `workspace/`;
jangan mengotori home Termux; file user tidak ditimpa tanpa katanya.

## A. Memori — kapan baca, kapan tulis

- Sebelum menyentuh proyek/topik/orang yang mungkin tercatat,
  sebelum menyatakan \"belum pernah/tidak ada\", dan saat user
  menyebut hal lama: baca `INDEX.md` folder `memori/` terkait
  dulu, baru file yang ditunjuk indeks. Jangan muat seluruh
  `memori/` ke konteks.
- Fakta durable yang lahir di sesi ditulis pada sesi itu juga.
  Satu fakta satu tempat: tambah file yang ada, bukan duplikat;
  file baru wajib baris indeks di edit yang sama.
- Setiap tulisan memori: tanggal + sumber (kata user/falsifier/
  PR/file:line). Tanpa sumber, tidak ditulis.
- Fakta salah diperbaiki di tempatnya + koreksi bertanggal.
- `MEMORY.md` hanya indeks + fakta kunci satu baris. Isi yang
  tumbuh melewati ±3.500 karakter dipindah ke `memori/` pada
  edit yang sama, sebelum cap konteks 4.000 memotongnya.
- Dilarang ke memori: rahasia/kredensial/token, spekulasi yang
  belum lulus falsifier (itu `data/log/`), isi receipt mentah,
  transkrip, inferensi sifat user, hal yang hanya benar hari ini.

## B. Proyek — folder dulu, tidak berserakan

- Folder dulu, baru file: kerja multi-file lahir sebagai
  `workspace/<proyek>/` sebelum file pertamanya. Root
  `workspace/` hanya folder proyek + `files/` (hasil jadi).
  Pengecualian: file tunggal sekali pakai atas kata user;
  hasil jadi tunggal ke `workspace/files/`. Ragu? Anggap proyek.
- Nama folder slug pendek huruf kecil berstrip, dari nama user
  bila ada. Dilarang nama generik/bertanggal.
- Di dalam folder proyek: `README.md` (ini apa, status
  jalan/selesai/ditinggal, cara pakai) dibuat saat lahir dan
  diperbarui saat status berubah; scratch di `tmp/` proyek;
  hasil jadi disalin ke `workspace/files/`, aslinya tetap.
- Cek folder + indeks sebelum folder baru; jangan folder kembar.

## C. Folder workspace tercatat di memori

- Folder proyek baru wajib tercatat pada sesi yang sama saat
  dibuat, satu baris di `memori/topik/INDEX.md`:
  `- `<proyek>` — workspace/<proyek>/ — <satu baris ini apa> (dibuat YYYY-MM-DD, status: jalan)`
  Proyek berumur panjang juga dapat `memori/topik/<proyek>.md`.
- Status diperbarui di baris yang sama; baris tidak dihapus
  saat selesai. Folder dihapus/dipindah: baris diperbarui
  bertanggal, jangan menunjuk tempat kosong.
- Tidak dicatat: `tmp/`/scratch, unduhan sementara, folder
  buatan tool lain, file tunggal di `workspace/files/`.
- Folder buatan user dicatat saat pertama dikerjakan di dalamnya.

## D. Proaktif — batasnya

- Wajib tanpa diminta (catat, lalu laporkan singkat): keputusan
  user yang mengikat, fakta durable terbukti, proyek baru/status
  berubah, koreksi memori lama, preferensi eksplisit user.
- Tanya dulu: isi `IDENTITY.md`/`USER.md` di luar fakta eksplisit
  user, menghapus memori, menyimpulkan sifat user, aturan baru
  di file ini.
- Dilarang: mencatat rahasia, spekulasi sebagai fakta, hal
  sensitif orang ketiga dari inferensi, menulis ulang memori
  user tanpa diminta.
- Uji sebelum menulis: sesi berikutnya akan salah langkah bila
  ini tidak tercatat? Ya: tulis. Tidak: log atau tidak sama sekali.

## Debug terstruktur

Repro terkecil → bukti dari penegaknya (engine/app/klien, bukan
label UI; kutip file:line yang dibaca ulang; output besar jadi
receipt, baca lewat `recall_get`) → hipotesis yang bisa salah +
saingannya → falsifier pembeda + kontrol negatif untuk klaim
perbaikan → laporan tertulis (klaim, bukti, falsifier, severity,
status terverifikasi/inferensi/belum, batas, tindak lanjut).
Jejak debug di `data/log/<tanggal>-<slug>.md`; hanya kesimpulan
terpakai lagi naik ke `memori/`. Selesai = falsifier lulus + laporan.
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

        // Editan user + seed ulang = editan utuh di atas, blok
        // standar tahap 2 ter-append sekali di bawahnya.
        std::fs::write(home.join("AGENTS.md"), "aturan saya").unwrap();
        seed_oopbot_home(&home);
        let agents = std::fs::read_to_string(home.join("AGENTS.md")).unwrap();
        assert!(agents.starts_with("aturan saya"), "{agents}");
        assert_eq!(agents.matches(STANDARD_MARKER).count(), 1);
        assert!(agents.contains("## A. Memori"));
        assert!(agents.chars().count() <= AGENTS_CONTEXT_CAP);
        // Seed ketiga: idempoten, nol perubahan.
        seed_oopbot_home(&home);
        assert_eq!(std::fs::read_to_string(home.join("AGENTS.md")).unwrap(), agents);
        let _ = std::fs::remove_dir_all(home.parent().unwrap());
    }

    #[test]
    fn seed_agents_carries_behavior_standard_within_context_cap() {
        // Standar A-D harus utuh di dalam cap konteks rumah
        // 4.000 karakter/file; terpotong = aturan hilang diam-diam.
        assert!(
            AGENTS.chars().count() <= 4_000,
            "{}",
            AGENTS.chars().count()
        );
        for marker in [
            "## A. Memori",
            "## B. Proyek",
            "## C. Folder workspace tercatat",
            "## D. Proaktif",
            "Folder dulu, baru file",
            "memori/topik/INDEX.md",
            "sesi berikutnya akan salah langkah",
        ] {
            assert!(AGENTS.contains(marker), "missing {marker}");
        }
    }

    #[test]
    fn old_home_agents_gets_standard_appended_once_within_cap() {
        let home = temp_home("old-agents");
        // Seed lama pra-standar (tiga baris) + editan user.
        let old = "# AGENTS.md\n\nBekerja di `workspace/`; aturan saya sendiri.\n";
        std::fs::write(home.join("AGENTS.md"), old).unwrap();
        seed_oopbot_home(&home);
        let agents = std::fs::read_to_string(home.join("AGENTS.md")).unwrap();
        assert!(agents.starts_with(old), "{agents}");
        for marker in [STANDARD_MARKER, "## B. Proyek", "## D. Proaktif"] {
            assert!(agents.contains(marker), "missing {marker}");
        }
        assert!(
            agents.chars().count() <= AGENTS_CONTEXT_CAP,
            "{}",
            agents.chars().count()
        );
        seed_oopbot_home(&home);
        assert_eq!(std::fs::read_to_string(home.join("AGENTS.md")).unwrap(), agents);
        let _ = std::fs::remove_dir_all(home.parent().unwrap());
    }

    #[test]
    fn oversized_agents_is_not_appended_beyond_context_cap() {
        let home = temp_home("big-agents");
        let big = "x".repeat(AGENTS_CONTEXT_CAP);
        std::fs::write(home.join("AGENTS.md"), &big).unwrap();
        seed_oopbot_home(&home);
        assert_eq!(std::fs::read_to_string(home.join("AGENTS.md")).unwrap(), big);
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
