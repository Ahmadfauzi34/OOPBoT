//! Peta offset teks lossy <-> byte mentah untuk truncasi berlabel.

/// Lossy-decode `bytes`, kembalikan teks plus peta batas karakter:
/// `(offset_teks, offset_byte_mentah)` untuk tiap batas. Byte invalid
/// menjadi satu U+FFFD (3 byte teks) yang mewakili 1..3 byte mentah,
/// jadi panjang teks lossy TIDAK sama dengan byte mentah terwakili —
/// label truncasi biner (shell, badan skill) wajib memakai peta ini, bukan
/// `String::from_utf8_lossy(..).len()`.
pub(crate) fn lossy_with_raw_map(bytes: &[u8]) -> (String, Vec<(usize, usize)>) {
    let mut text = String::new();
    let mut map = vec![(0, 0)];
    let mut rest = bytes;
    let mut raw_base = 0usize;
    loop {
        match std::str::from_utf8(rest) {
            Ok(valid) => {
                for (i, ch) in valid.char_indices() {
                    text.push(ch);
                    map.push((text.len(), raw_base + i + ch.len_utf8()));
                }
                break;
            }
            Err(e) => {
                let valid = &rest[..e.valid_up_to()];
                // SAFETY: valid_up_to menjamin awalan ini UTF-8 valid.
                let valid = unsafe { std::str::from_utf8_unchecked(valid) };
                for (i, ch) in valid.char_indices() {
                    text.push(ch);
                    map.push((text.len(), raw_base + i + ch.len_utf8()));
                }
                let bad = e.error_len().unwrap_or(rest.len() - e.valid_up_to());
                text.push('\u{fffd}');
                raw_base += e.valid_up_to() + bad;
                map.push((text.len(), raw_base));
                rest = &rest[e.valid_up_to() + bad..];
                if rest.is_empty() {
                    break;
                }
            }
        }
    }
    (text, map)
}
