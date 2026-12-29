//! Receipt guard satu bentuk (plan pengoptimalan PR 5): peristiwa guard
//! PR 1-4 (timeout, truncasi, retry habis, sanitasi membuang) meninggalkan
//! satu baris beralasan di `data/log/guard.log`, dedup sebab sama
//! berurutan seperti receipt standar, ter-cap 100 baris terakhir.
//! Baris tidak pernah memuat isi hasil tool mentah — hanya nama tool,
//! batas, hitungan byte, kelas, dan sebab.

use std::path::PathBuf;

const MAX_LINES: usize = 100;

fn clean(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_whitespace() || c == '=' {
                '-'
            } else {
                c
            }
        })
        .collect()
}

pub(crate) fn timeout_line(tool: &str, batas_secs: u64) -> String {
    format!("guard: timeout tool={} batas={}s", clean(tool), batas_secs)
}

pub(crate) fn truncate_line(tool: &str, shown_bytes: usize, total_bytes: usize) -> String {
    format!(
        "guard: truncate tool={} {}/{} byte",
        clean(tool),
        shown_bytes,
        total_bytes
    )
}

pub(crate) fn retry_line(kelas: &str, percobaan: usize) -> String {
    format!("guard: retry habis kelas={} percobaan={}", clean(kelas), percobaan)
}

pub(crate) fn sanitize_line(buang: usize, sebab: &str) -> String {
    format!("guard: sanitize buang={} sebab={}", buang, clean(sebab))
}

pub(crate) fn thinking_line(model: &str, diminta: &str, hasil: &str, sebab: &str) -> String {
    format!(
        "guard: thinking model={} diminta={} hasil={} sebab={}",
        clean(model),
        clean(diminta),
        clean(hasil),
        clean(sebab)
    )
}

pub(crate) fn pipe_line(tool: &str, batas_secs: u64, pid: Option<u32>) -> String {
    // pid None (pemimpin sudah ter-reap) berarti grup TIDAK dibunuh —
    // receipt menyatakannya, bukan mengklaim grup dihentikan.
    let pid = match pid {
        Some(pid) => pid.to_string(),
        None => "none-grup-tidak-dibunuh".to_string(),
    };
    format!(
        "guard: pipe tool={} batas={}s sebab=pipa-tidak-tutup pid={}",
        clean(tool),
        batas_secs,
        pid
    )
}

pub(crate) fn ssrf_line(tool: &str, host: &str, sebab: &str) -> String {
    format!(
        "guard: ssrf tool={} host={} sebab={}",
        clean(tool),
        clean(host),
        clean(sebab)
    )
}

fn log_path() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("OOPBOT_CONFIG_DIR") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir).join("data/log/guard.log"));
        }
    }
    let home = std::env::var("HOME").ok()?;
    Some(PathBuf::from(home).join(".oopbot/data/log/guard.log"))
}

/// Tambahkan satu baris ke log di `path`: dedup bila baris terakhir sama
/// persis, pangkas ke 100 baris terakhir, tulis temp+rename supaya crash
/// tidak memotong log lama. Kegagalan tulis tidak mengubah hasil guard.
pub(crate) fn append_line(path: &std::path::Path, line: &str) {
    let Some(dir) = path.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let existing = std::fs::read_to_string(path).unwrap_or_default();
    let mut lines: Vec<&str> = existing.lines().collect();
    if lines.last() == Some(&line) {
        return;
    }
    lines.push(line);
    let keep = lines.len().saturating_sub(MAX_LINES);
    let body = lines[keep..].join("\n") + "\n";
    let tmp = dir.join(format!(".guard.log.tmp-{}", std::process::id()));
    if std::fs::write(&tmp, body).is_ok() && std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Catat peristiwa guard ke log rumah; kembalikan barisnya supaya pemanggil
/// bisa menampilkannya juga di timeline/hasil yang sama.
pub(crate) fn record(line: String) -> String {
    if let Some(path) = log_path() {
        append_line(&path, &line);
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_have_one_shape_and_no_raw_content() {
        assert_eq!(timeout_line("run_shell", 60), "guard: timeout tool=run_shell batas=60s");
        assert_eq!(
            pipe_line("run_shell", 2, Some(42)),
            "guard: pipe tool=run_shell batas=2s sebab=pipa-tidak-tutup pid=42"
        );
        assert_eq!(
            truncate_line("read_file", 100_000, 1_000_000),
            "guard: truncate tool=read_file 100000/1000000 byte"
        );
        assert_eq!(retry_line("provider-transient", 3), "guard: retry habis kelas=provider-transient percobaan=3");
        assert_eq!(sanitize_line(2, "jawaban yatim"), "guard: sanitize buang=2 sebab=jawaban-yatim");
        assert_eq!(
            thinking_line("gemini-3.5-flash-lite", "off", "minimal", "clamp"),
            "guard: thinking model=gemini-3.5-flash-lite diminta=off hasil=minimal sebab=clamp"
        );
        assert_eq!(
            pipe_line("run_shell", 2, None),
            "guard: pipe tool=run_shell batas=2s sebab=pipa-tidak-tutup pid=none-grup-tidak-dibunuh"
        );
        // Nama berisi spasi/= tidak bisa menyuntikkan field kedua.
        assert_eq!(timeout_line("a b=c", 1), "guard: timeout tool=a-b-c batas=1s");
    }

    #[test]
    fn append_dedups_consecutive_and_caps_at_100() {
        let dir = std::env::temp_dir().join(format!("guard-receipt-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("data/log/guard.log");
        append_line(&path, "guard: timeout tool=x batas=1s");
        append_line(&path, "guard: timeout tool=x batas=1s");
        let body = std::fs::read_to_string(&path).unwrap();
        assert_eq!(body.lines().count(), 1, "dedup sebab sama berurutan");
        for i in 0..150 {
            append_line(&path, &format!("guard: retry habis kelas=k{i} percobaan=3"));
        }
        let body = std::fs::read_to_string(&path).unwrap();
        assert_eq!(body.lines().count(), 100);
        assert!(body.lines().last().unwrap().contains("kelas=k149"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
