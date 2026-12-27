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

/// Penanda blok standar perilaku A-D versi kini (jalur eksplisit).
const STANDARD_MARKER: &str = "<!-- oopbot:standar-perilaku v3 -->";
/// Penanda blok v1 (jalur relatif rumah): rumah berpenanda ini
/// wajib ter-update — cwd agen `~/.oopbot/workspace`, jadi jalur
/// relatif membuat `ls memori` gagal dan `workspace/workspace/`
/// bersarang. Blok v1 diganti di tempat, bukan ditumpuk.
const STANDARD_MARKER_V1: &str = "<!-- oopbot:standar-perilaku v1 -->";
/// Penanda blok v2: rumah berpenanda ini naik ke v3 di tempat
/// (tanggal indeks dari perangkat, anti slash ganda, distilasi
/// indeks), bukan ditumpuk.
const STANDARD_MARKER_V2: &str = "<!-- oopbot:standar-perilaku v2 -->";
/// Baris penutup blok standar lama: batas akhir blok saat
/// diganti, supaya editan user sesudah blok tetap utuh.
const STANDARD_OLD_TAIL: &str = "lulus + laporan.";
/// Cap konteks rumah per file; blok yang mendarat di luar cap tidak
/// pernah terbaca agen, jadi append yang melewatinya tidak dilakukan.
const AGENTS_CONTEXT_CAP: usize = 4_000;

/// Rumah lama: blok standar berpenanda dipasang/diperbarui
/// sekali, editan user di luar blok utuh. Tanpa penanda: append
/// blok v3. Berpenanda v1/v2: blok lama diganti v3 di tempat (prefix
/// dan suffix di luar blok verbatim). Berpenanda v3: tidak disentuh. Judul
/// A-D tanpa penanda: tidak disentuh. Idempoten.
/// Hasil yang melewati cap konteks 4.000 karakter TIDAK ditulis
/// — standar yang tak terbaca lebih buruk daripada dinyatakan
/// belum terpasang; user bisa memangkas/memindah isi lalu seed
/// berikutnya memasang. Symlink/bukan file reguler tidak diikuti.
fn ensure_agents_standard(config_dir: &Path) {
    sweep_stale_temps(config_dir, ".AGENTS.md.tmp-");
    let path = config_dir.join("AGENTS.md");
    let Ok(meta) = std::fs::symlink_metadata(&path) else {
        receipt(config_dir, "refuse missing");
        return;
    };
    if !meta.is_file() {
        receipt(config_dir, "refuse not-regular-file");
        return;
    }
    let Ok(existing) = std::fs::read_to_string(&path) else {
        receipt(config_dir, "refuse unreadable");
        return;
    };
    if existing.contains(STANDARD_MARKER) {
        return;
    }
    let body = AGENTS.strip_prefix("# AGENTS.md\n").unwrap_or(AGENTS);
    for (marker, upgrade, refuse) in [
        (STANDARD_MARKER_V2, "upgrade v2->v3", "refuse v2-tail-missing"),
        (STANDARD_MARKER_V1, "upgrade v1->v3", "refuse v1-tail-missing"),
    ] {
        let Some(start) = existing.find(marker) else { continue };
        // Ganti blok lama di tempat: dari penandanya sampai
        // baris penutupnya; editan user di luar blok verbatim.
        // Penutup tak ditemukan (blok diedit user) = jangan
        // tebak batasnya, file tidak disentuh.
        let Some(tail) = existing[start..].find(STANDARD_OLD_TAIL) else {
            receipt(config_dir, refuse);
            return;
        };
        let mut end = start + tail + STANDARD_OLD_TAIL.len();
        if existing[end..].starts_with('\n') {
            end += 1;
        }
        let updated = format!("{}{body}{}", &existing[..start], &existing[end..]);
        if updated.chars().count() > AGENTS_CONTEXT_CAP {
            receipt(config_dir, "refuse oversize-cap");
            return;
        }
        match write_atomic(&path, &updated, &meta) {
            Ok(()) => receipt(config_dir, upgrade),
            Err(_) => receipt(config_dir, "refuse write-failed"),
        }
        return;
    }
    if existing.contains("## A. Memori") {
        // Judul standar tanpa penanda: blok buatan/diubah user,
        // jangan tumpuk blok kedua — tapi jangan diam juga,
        // cabang ini dulu satu-satunya sentuhan tanpa receipt.
        receipt(config_dir, "refuse heading-without-marker");
        return;
    }
    let block = format!("\n\n{body}"); // body diawali STANDARD_MARKER
    if existing.chars().count() + block.chars().count() > AGENTS_CONTEXT_CAP {
        receipt(config_dir, "refuse oversize-cap");
        return;
    }
    match write_atomic(&path, &format!("{existing}{block}"), &meta) {
        Ok(()) => receipt(config_dir, "append v3"),
        Err(_) => receipt(config_dir, "refuse write-failed"),
    }
}

/// Tulis atomik temp+rename di folder yang sama: crash di tengah
/// tidak pernah memotong AGENTS.md — yang terlihat file lama utuh
/// atau file baru utuh, editan user di luar blok tidak hilang.
/// Temp yatim sesudah crash tidak dibaca siapa pun; rename gagal
/// membersihkannya. Izin file lama dipertahankan.
fn write_atomic(path: &Path, contents: &str, meta: &std::fs::Metadata) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let tmp = dir.join(format!(
        ".AGENTS.md.tmp-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        drop(file);
        let _ = std::fs::set_permissions(&tmp, meta.permissions());
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Batas baris log receipt: cukup untuk falsifier membaca
/// sentuhan terakhir, tidak tumbuh selamanya di rumah user.
const RECEIPT_LOG_MAX_LINES: usize = 100;
/// Temp tulis atomik yang lebih tua dari ini dianggap yatim
/// crash dan disapu; yang lebih muda bisa milik host lain yang
/// sedang menulis, jangan disentuh.
const STALE_TEMP_AGE: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// Sapu temp yatim crash (`.AGENTS.md.tmp-*` basi) di folder
/// rumah: salinan penuh AGENTS.md tidak tertinggal selamanya.
/// Hanya file/symlink berawalan persis itu dan cukup tua;
/// direktori dan temp segar (host lain mungkin sedang menulis)
/// tidak disentuh.
fn sweep_stale_temps(dir: &Path, prefix: &str) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with(prefix) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else { continue };
        if meta.is_dir() {
            continue;
        }
        let stale = meta
            .modified()
            .ok()
            .and_then(|mtime| mtime.elapsed().ok())
            .is_some_and(|age| age >= STALE_TEMP_AGE);
        if stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Receipt satu baris tiap host start menyentuh standar
/// (append/upgrade/refuse+sebab) di log host yang sudah ada
/// (`data/log/`): penolakan diam tak terbedakan dari berhasil,
/// falsifier perangkat membaca baris ini, bukan menebak isi
/// AGENTS.md. Sudah-v3 = tidak menyentuh, tidak ada baris.
/// Refuse sebab sama berurutan tidak menambah baris (keadaan
/// belum berubah, baris lama sudah menyatakan sebabnya), dan
/// log dipangkas ke RECEIPT_LOG_MAX_LINES baris terakhir —
/// refuse tiap start tidak membengkakkan rumah user.
fn receipt(config_dir: &Path, outcome: &str) {
    let dir = config_dir.join("data/log");
    let _ = std::fs::create_dir_all(&dir);
    sweep_stale_temps(&dir, ".agents-standard.log.tmp-");
    let path = dir.join("agents-standard.log");
    let line = format!("agents-standard: {outcome}");
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let mut lines: Vec<&str> = existing.lines().collect();
    if outcome.starts_with("refuse") && lines.last() == Some(&line.as_str()) {
        // Dedup: hanya pangkas bila log lama sudah melewati cap.
        if lines.len() <= RECEIPT_LOG_MAX_LINES {
            return;
        }
    } else {
        lines.push(&line);
    }
    if lines.len() > RECEIPT_LOG_MAX_LINES {
        lines.drain(..lines.len() - RECEIPT_LOG_MAX_LINES);
    }
    let mut contents = lines.join("\n");
    contents.push('\n');
    // Tulis ulang utuh (pangkas butuh itu) lewat temp+rename di
    // folder yang sama: crash tidak memotong log lama.
    let tmp = dir.join(format!(".agents-standard.log.tmp-{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    if std::fs::write(&tmp, contents).is_ok() && std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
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
<!-- oopbot:standar-perilaku v3 -->

Kontrak kerja agen. Cwd-mu `~/.oopbot/workspace/`; tulis
jalur persis contoh dari rumah `~/.oopbot/`, bukan relatif
cwd, jangan gabung folder ber-slash-akhir (`memori/` tak
ditemukan, `workspace/workspace/` bersarang, `memori//INDEX.md`
slash ganda; dilarang). File user tak ditimpa tanpa katanya.

## A. Memori — kapan baca, kapan tulis

- Sebelum menyentuh proyek/topik/orang tercatat, menyatakan
  \"belum pernah/tidak ada\", atau user menyebut hal lama:
  baca `~/.oopbot/memori/<folder>/INDEX.md` terkait, lalu file
  yang ditunjuknya. Jangan muat seluruh `~/.oopbot/memori/`.
- Fakta durable ditulis sesi itu juga, satu fakta satu
  tempat; file baru wajib baris indeks.
- Setiap tulisan memori: tanggal dari `date +%F` perangkat
  (dilarang menebak/mengingat tanggal) + sumber (kata user/
  falsifier/PR/file:line). Tanpa sumber, tidak ditulis.
- Fakta salah diperbaiki di tempatnya + koreksi bertanggal.
- `~/.oopbot/MEMORY.md` hanya indeks + fakta kunci; isi
  >±3.500 karakter pindah ke `~/.oopbot/memori/` (cap 4.000).
- Dilarang ke memori: rahasia, spekulasi belum falsifier
  (itu `~/.oopbot/data/log/`), receipt mentah, transkrip,
  inferensi sifat user, hal hanya benar hari ini.

## B. Proyek — folder dulu, tidak berserakan

- Folder dulu, baru file: kerja multi-file lahir sebagai
  `~/.oopbot/workspace/<proyek>/` sebelum file pertamanya
  (dari cwd: `./<proyek>/`, BUKAN `workspace/<proyek>/`).
  Root-nya hanya folder proyek + `files/`; kecuali file
  tunggal sekali pakai atas kata user ke
  `~/.oopbot/workspace/files/`. Ragu? Anggap proyek.
- Nama slug pendek berstrip; dilarang generik/bertanggal.
- Di folder proyek: `README.md` (apa, status, cara pakai)
  lahir bersama folder, diperbarui saat status berubah;
  scratch `<proyek>/tmp/`.
- Cek folder + indeks dulu; jangan folder kembar.

## C. Folder workspace tercatat di memori

- Folder proyek baru tercatat sesi yang sama, satu baris
  di `~/.oopbot/memori/topik/INDEX.md`:
  `- `<proyek>` — ~/.oopbot/workspace/<proyek>/ — <satu baris ini apa> (dibuat YYYY-MM-DD, status: jalan)`
  Proyek panjang juga dapat `~/.oopbot/memori/topik/<proyek>.md`.
- Status diperbarui di baris sama; selesai baris tak
  dihapus; pindah/hapus diperbarui bertanggal.
- Tidak dicatat: scratch, unduhan sementara, folder tool
  lain, file tunggal di `~/.oopbot/workspace/files/`.
- Folder buatan user dicatat saat pertama dikerjakan.
- Indeks >200 baris: distilasi — proyek selesai pindah satu
  baris ke `~/.oopbot/memori/topik/arsip-YYYY.md`, indeks
  aktif hanya yang hidup; detail tetap di README proyek.

## D. Proaktif — batasnya

- Wajib tanpa diminta (catat, lapor singkat): keputusan
  mengikat, fakta durable, proyek/status berubah, koreksi
  memori, preferensi eksplisit user.
- Tanya dulu: `~/.oopbot/IDENTITY.md`/`~/.oopbot/USER.md` di luar
  fakta eksplisit, menghapus memori, menyimpulkan sifat
  user, aturan baru di file ini.
- Dilarang: rahasia, spekulasi sebagai fakta, inferensi
  orang ketiga, menulis ulang memori user.
- Uji: sesi berikutnya akan salah langkah bila tak tercatat?
  Ya: tulis. Tidak: log atau tidak sama sekali.

## Debug terstruktur

Repro terkecil → bukti penegak (engine/app/klien, bukan
label UI; file:line dibaca ulang; output besar receipt via
`recall_get`) → hipotesis bisa salah + saingan → falsifier
+ kontrol negatif → laporan (klaim, bukti, falsifier,
severity, status, batas, tindak lanjut). Jejak di
`~/.oopbot/data/log/<tanggal>-<slug>.md`; hanya kesimpulan
terpakai naik ke memori. Selesai = falsifier lulus + laporan.
";

const MEMORY: &str = "\
# MEMORY.md

Indeks memori terkurasi, ringkas. Detailnya di `~/.oopbot/memori/` — file ini hanya
peta, bukan seluruh memori.

## Tentang user

_(belum ada — terisi dari percakapan, bukan tebakan)_

## Detail

- `~/.oopbot/memori/harian/` — catatan per tanggal
- `~/.oopbot/memori/orang/` — satu file per orang
- `~/.oopbot/memori/grup/` — satu file per grup
- `~/.oopbot/memori/topik/` — pengetahuan proyek/topik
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
        assert!(AGENTS.contains(STANDARD_MARKER));
        assert!(!AGENTS.contains(STANDARD_MARKER_V1));
        assert!(!AGENTS.contains(STANDARD_MARKER_V2));
        for marker in [
            "## A. Memori",
            "## B. Proyek",
            "## C. Folder workspace tercatat",
            "## D. Proaktif",
            "Folder dulu, baru file",
            // Jalur eksplisit: cwd agen ~/.oopbot/workspace,
            // jalur relatif rumah terbukti gagal di perangkat.
            "~/.oopbot/memori/topik/INDEX.md",
            "~/.oopbot/workspace/<proyek>/",
            "`workspace/workspace/`",
            "bersarang",
            "sesi berikutnya akan salah langkah",
            "date +%F",
            "memori//INDEX.md",
            "arsip-YYYY.md",
            "~/.oopbot/MEMORY.md",
        ] {
            assert!(AGENTS.contains(marker), "missing {marker}");
        }
    }

    #[test]
    fn old_home_agents_gets_standard_appended_once_within_cap() {
        let home = temp_home("old-agents");
        // Seed lama pra-standar verbatim (308 karakter, rumah
        // target tahap 2): blok append wajib muat di bawah cap.
        let old = "# AGENTS.md\n\nInstruksi kerja agen di rumah ini. Tulis cara kerja yang kamu mau; agen\nmembacanya sebagai kontrak, bukan saran.\n\n- Bekerja di `workspace/`; jangan mengotori home Termux.\n- Memori jangka panjang tinggal di `memori/`; `MEMORY.md` hanya indeksnya.\n- File milik user tidak ditimpa tanpa kata user.\n";
        assert_eq!(old.chars().count(), 308);
        std::fs::write(home.join("AGENTS.md"), old).unwrap();
        seed_oopbot_home(&home);
        let agents = std::fs::read_to_string(home.join("AGENTS.md")).unwrap();
        assert!(agents.starts_with(old), "{agents}");
        for marker in [STANDARD_MARKER, "## B. Proyek", "## D. Proaktif"] {
            assert!(agents.contains(marker), "missing {marker}");
        }
        assert!(
            agents.chars().count() < 3_900,
            "{}",
            agents.chars().count()
        );
        seed_oopbot_home(&home);
        assert_eq!(std::fs::read_to_string(home.join("AGENTS.md")).unwrap(), agents);
        let _ = std::fs::remove_dir_all(home.parent().unwrap());
    }

    #[test]
    fn v1_home_block_is_replaced_in_place_by_v3() {
        let home = temp_home("v1-to-v3");
        // Blok v1 bentuk aslinya: penanda v1, jalur relatif,
        // baris penutup yang sama; editan user di kedua sisi.
        let v1 = "# AGENTS.md\n\naturan saya di atas\n\n<!-- oopbot:standar-perilaku v1 -->\n\nKontrak kerja agen. Bekerja di `workspace/`.\n\n## A. Memori — kapan baca, kapan tulis\n\n- baca `memori/topik/INDEX.md`\n\n## Debug terstruktur\n\nSelesai = falsifier\nlulus + laporan.\n\naturan saya di bawah\n";
        std::fs::write(home.join("AGENTS.md"), v1).unwrap();
        seed_oopbot_home(&home);
        let agents = std::fs::read_to_string(home.join("AGENTS.md")).unwrap();
        // Editan user di luar blok verbatim, blok v1 hilang,
        // v3 tepat sekali dengan jalur eksplisit.
        assert!(agents.starts_with("# AGENTS.md\n\naturan saya di atas\n\n"), "{agents}");
        assert!(agents.ends_with("\naturan saya di bawah\n"), "{agents}");
        assert!(!agents.contains(STANDARD_MARKER_V1), "{agents}");
        assert_eq!(agents.matches(STANDARD_MARKER).count(), 1);
        assert!(agents.contains("~/.oopbot/memori/topik/INDEX.md"));
        assert!(agents.contains("~/.oopbot/workspace/<proyek>/"));
        assert!(!agents.contains("Bekerja di `workspace/`"), "{agents}");
        assert!(agents.chars().count() <= AGENTS_CONTEXT_CAP);
        // Idempoten: seed ulang nol perubahan.
        seed_oopbot_home(&home);
        assert_eq!(std::fs::read_to_string(home.join("AGENTS.md")).unwrap(), agents);
        let _ = std::fs::remove_dir_all(home.parent().unwrap());
    }

    #[test]
    fn v2_seed_fresh_install_shape_upgrades_to_v3_seed() {
        // Rumah ter-seed v2 utuh (instal v0.5.44): sesudah seed
        // ulang isinya persis seed v3, di bawah cap, receipt
        // upgrade tepat satu baris; start kedua nol perubahan.
        let home = temp_home("v2-seed");
        let v2 = AGENTS.replacen(STANDARD_MARKER, STANDARD_MARKER_V2, 1);
        std::fs::write(home.join("AGENTS.md"), v2).unwrap();
        seed_oopbot_home(&home);
        assert_eq!(std::fs::read_to_string(home.join("AGENTS.md")).unwrap(), AGENTS);
        assert_eq!(receipt_log(&home), "agents-standard: upgrade v2->v3\n");
        seed_oopbot_home(&home);
        assert_eq!(std::fs::read_to_string(home.join("AGENTS.md")).unwrap(), AGENTS);
        assert_eq!(receipt_log(&home), "agents-standard: upgrade v2->v3\n");
        let _ = std::fs::remove_dir_all(home.parent().unwrap());
    }

    #[test]
    fn v2_home_block_upgrade_keeps_user_edits_outside_block() {
        let home = temp_home("v2-to-v3-edits");
        let v2 = format!(
            "# AGENTS.md\n\naturan saya di atas\n\n{}\n\naturan saya di bawah\n",
            AGENTS
                .strip_prefix("# AGENTS.md\n")
                .unwrap()
                .replacen(STANDARD_MARKER, STANDARD_MARKER_V2, 1)
                .trim_end()
        );
        std::fs::write(home.join("AGENTS.md"), v2).unwrap();
        seed_oopbot_home(&home);
        let agents = std::fs::read_to_string(home.join("AGENTS.md")).unwrap();
        assert!(agents.starts_with("# AGENTS.md\n\naturan saya di atas\n\n"), "{agents}");
        assert!(agents.ends_with("\naturan saya di bawah\n"), "{agents}");
        assert!(!agents.contains(STANDARD_MARKER_V2), "{agents}");
        assert_eq!(agents.matches(STANDARD_MARKER).count(), 1);
        assert!(agents.chars().count() <= AGENTS_CONTEXT_CAP);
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

    fn receipt_log(home: &Path) -> String {
        std::fs::read_to_string(home.join("data/log/agents-standard.log")).unwrap_or_default()
    }

    #[test]
    fn standard_touch_leaves_one_receipt_line_and_second_start_none() {
        let home = temp_home("receipt-append");
        std::fs::write(home.join("AGENTS.md"), "aturan saya").unwrap();
        seed_oopbot_home(&home);
        assert_eq!(receipt_log(&home), "agents-standard: append v3\n");
        // Sudah v3: start berikutnya tidak menyentuh, nol baris baru.
        seed_oopbot_home(&home);
        assert_eq!(receipt_log(&home), "agents-standard: append v3\n");
        let _ = std::fs::remove_dir_all(home.parent().unwrap());
    }

    #[test]
    fn refused_standard_leaves_reasoned_receipt() {
        let home = temp_home("receipt-refuse");
        let big = "x".repeat(AGENTS_CONTEXT_CAP);
        std::fs::write(home.join("AGENTS.md"), &big).unwrap();
        seed_oopbot_home(&home);
        assert_eq!(receipt_log(&home), "agents-standard: refuse oversize-cap\n");
        assert_eq!(std::fs::read_to_string(home.join("AGENTS.md")).unwrap(), big);
        let _ = std::fs::remove_dir_all(home.parent().unwrap());
    }

    #[test]
    fn heading_without_marker_refuses_with_receipt_once() {
        let home = temp_home("receipt-heading");
        let user = "# AGENTS.md\n\n## A. Memori\n\naturan saya sendiri\n";
        std::fs::write(home.join("AGENTS.md"), user).unwrap();
        seed_oopbot_home(&home);
        assert_eq!(std::fs::read_to_string(home.join("AGENTS.md")).unwrap(), user);
        assert_eq!(
            receipt_log(&home),
            "agents-standard: refuse heading-without-marker\n"
        );
        // Refuse sebab sama berurutan tidak menambah baris.
        seed_oopbot_home(&home);
        assert_eq!(
            receipt_log(&home),
            "agents-standard: refuse heading-without-marker\n"
        );
        let _ = std::fs::remove_dir_all(home.parent().unwrap());
    }

    #[test]
    fn receipt_log_is_capped_and_repeated_refuse_deduped() {
        let home = temp_home("receipt-cap");
        std::fs::create_dir_all(home.join("data/log")).unwrap();
        let planted: String = (0..150)
            .map(|i| format!("agents-standard: baris-{i}\n"))
            .collect();
        std::fs::write(home.join("data/log/agents-standard.log"), planted).unwrap();
        let big = "x".repeat(AGENTS_CONTEXT_CAP);
        std::fs::write(home.join("AGENTS.md"), &big).unwrap();
        seed_oopbot_home(&home);
        let log = receipt_log(&home);
        assert_eq!(log.lines().count(), RECEIPT_LOG_MAX_LINES, "{log}");
        assert!(log.ends_with("agents-standard: refuse oversize-cap\n"), "{log}");
        assert!(!log.contains("baris-0\n"), "{log}");
        // Start berikut refuse sama: nol baris baru, cap tetap.
        seed_oopbot_home(&home);
        assert_eq!(receipt_log(&home), log);
        let _ = std::fs::remove_dir_all(home.parent().unwrap());
    }

    #[test]
    fn stale_agents_temp_is_swept_fresh_one_kept() {
        let home = temp_home("temp-sweep");
        std::fs::write(home.join("AGENTS.md"), "aturan saya").unwrap();
        let stale = home.join(".AGENTS.md.tmp-999-0");
        std::fs::write(&stale, "salinan yatim").unwrap();
        let old = std::time::SystemTime::now()
            - STALE_TEMP_AGE
            - std::time::Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(&stale)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let fresh = home.join(".AGENTS.md.tmp-888-0");
        std::fs::write(&fresh, "mungkin host lain menulis").unwrap();
        seed_oopbot_home(&home);
        assert!(!stale.exists());
        assert!(fresh.exists());
        let _ = std::fs::remove_dir_all(home.parent().unwrap());
    }

    #[test]
    fn atomic_write_failure_keeps_original_and_cleans_temp() {
        // Rename file->direktori gagal: target asli utuh, temp
        // dibersihkan — bentuk crash/gagal di tengah tulis tidak
        // pernah memotong isi lama.
        let home = temp_home("atomic-fail");
        let target = home.join("AGENTS.md");
        std::fs::create_dir_all(&target).unwrap();
        let meta = std::fs::metadata(&target).unwrap();
        assert!(write_atomic(&target, "baru", &meta).is_err());
        assert!(target.is_dir());
        let leftovers: Vec<_> = std::fs::read_dir(&home)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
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
