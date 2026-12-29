//! Helper filesystem bersama (pembacaan JSON aman & penulisan file atomik).

use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

static ATOMIC_WRITE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Membaca file JSON dari disk dan mengembalikan objek kosong `{}` jika file tidak ada atau tidak valid.
pub(crate) fn read_json_file(path: &Path) -> Value {
    if let Ok(content) = std::fs::read_to_string(path) {
        if let Ok(val) = serde_json::from_str(&content) {
            return val;
        }
    }
    json!({})
}

/// Karantina berkas JSON korup sebelum ditimpa: berkas non-kosong
/// yang tidak valid JSON atau bukan objek dipindah byte-identik ke
/// `conflicts/<nama>.corrupt-<stamp>` di folder yang sama (mode
/// 0o600 — isinya mungkin masih memuat kredensial), bukan ditimpa
/// diam oleh pembaca yang mengembalikan `{}`. Berkas absen/kosong/
/// sah tidak disentuh. Mengembalikan path karantina bila dipindah.
pub(crate) fn quarantine_corrupt_json(path: &Path) -> std::io::Result<Option<std::path::PathBuf>> {
    // Baca byte, bukan teks: berkas korup non-UTF-8 tetap korup dan
    // wajib karantina byte-identik, bukan lolos karena gagal decode.
    // Kegagalan apa pun adalah Err: pemanggil berhenti sebelum tulis,
    // berkas asli tidak ditimpa diam (jalur pemulihan = perbaiki
    // sebab gagalnya, lalu ulangi operasi yang sama).
    let content = match std::fs::read(path) {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if content.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(None);
    }
    if let Ok(val) = serde_json::from_slice::<Value>(&content) {
        if val.is_object() {
            return Ok(None);
        }
    }
    quarantine_file(path, "corrupt", None).map(Some)
}

/// Pindah berkas apa adanya ke `conflicts/<nama>.<label>-<stamp>`
/// 0o600. Dipakai karantina korup dan salinan root basi yang tidak
/// boleh bangkit lagi sesudah salinan system/ dikarantina.
pub(crate) fn quarantine_file(
    path: &Path,
    label: &str,
    conflicts_dir: Option<&Path>,
) -> std::io::Result<std::path::PathBuf> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "no parent dir"))?;
    let conflicts = conflicts_dir
        .map(|d| d.to_path_buf())
        .unwrap_or_else(|| parent.join("conflicts"));
    std::fs::create_dir_all(&conflicts)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&conflicts, std::fs::Permissions::from_mode(0o700))?;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = ATOMIC_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut dest_name = path
        .file_name()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "no file name"))?
        .to_os_string();
    dest_name.push(format!(
        ".{}-{}-{}-{}",
        label,
        stamp,
        std::process::id(),
        seq
    ));
    let dest = conflicts.join(dest_name);
    std::fs::rename(path, &dest)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(dest)
}

/// Hitung SHA-256 hash dan format sebagai lowercase hex string (FIPS 180-2 self-contained)
pub(crate) fn sha256_hex(data: &[u8]) -> String {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let k: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let mut a = h[0];
        let mut b = h[1];
        let mut c = h[2];
        let mut d = h[3];
        let mut e = h[4];
        let mut f = h[5];
        let mut g = h[6];
        let mut h_val = h[7];

        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h_val
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h_val = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(h_val);
    }

    let mut out = String::with_capacity(64);
    for val in h {
        out.push_str(&format!("{:08x}", val));
    }
    out
}

/// Menulis teks secara atomik ke `path` melalui file sementara di direktori yang sama + `sync_all` + `rename`.
/// Jika `unix_mode` diberikan (misalnya `Some(0o600)`), permission disetel pada file sementara sebelum `rename`.
pub(crate) fn write_text_atomic(
    path: &Path,
    content: &str,
    unix_mode: Option<u32>,
) -> std::io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;

    let seq = ATOMIC_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let base_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp_path = parent.join(format!(".{}.tmp.{}.{}", base_name, pid, seq));

    let write_res = (|| -> std::io::Result<()> {
        #[cfg(unix)]
        let mut file = {
            use std::os::unix::fs::OpenOptionsExt;
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            if let Some(mode) = unix_mode {
                opts.mode(mode);
            }
            opts.open(&tmp_path)?
        };
        #[cfg(not(unix))]
        let mut file = {
            let _ = unix_mode;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp_path)?
        };

        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        drop(file);

        #[cfg(unix)]
        if let Some(mode) = unix_mode {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(&tmp_path, perms)?;
        }

        std::fs::rename(&tmp_path, path)?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    write_res
}

/// Menulis nilai JSON terformat rapi secara atomik ke `path`.
pub(crate) fn write_json_atomic(
    path: &Path,
    val: &Value,
    unix_mode: Option<u32>,
) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(val)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    write_text_atomic(path, &format!("{}\n", text), unix_mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_json_atomic_writes_and_sets_mode_and_cleans_up_on_error() {
        let dir =
            std::env::temp_dir().join(format!("oopbot_common_fs_atomic_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let target = dir.join("nested/auth.json");

        write_json_atomic(&target, &json!({ "k": "v" }), Some(0o600)).unwrap();
        let parsed = read_json_file(&target);
        assert_eq!(parsed["k"], "v");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Writing when target is an existing directory must fail and clean up its temp file
        let blocked = dir.join("blocked_dir");
        std::fs::create_dir_all(&blocked).unwrap();
        assert!(write_text_atomic(&blocked, "oops", None).is_err());

        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty(), "leftover tmp files: {:?}", leftovers);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
