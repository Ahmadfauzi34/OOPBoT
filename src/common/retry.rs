//! Klasifikasi retry error provider di satu titik (plan pengoptimalan PR 3).
//!
//! Non-retryable (401/403 kredensial, 400 malformed, kredit habis) langsung
//! error jujur tanpa jeda sia-sia. Retryable (429/503/5xx transien, putus
//! jaringan) retry terbatas dengan backoff, menghormati `Retry-After` bila
//! provider menyebutnya. Tanpa bailout paksa: habis percobaan = error final
//! berlabel kelas, sesi bisa dilanjut user.

/// Kelas error provider untuk keputusan retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RetryClass {
    /// Jangan retry: jeda pasti sia-sia.
    NonRetryable { label: &'static str },
    /// Boleh retry terbatas; `retry_after_ms` dari provider bila ada.
    Retryable {
        label: &'static str,
        retry_after_ms: Option<u64>,
    },
}

impl RetryClass {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::NonRetryable { label } | Self::Retryable { label, .. } => label,
        }
    }
    pub(crate) fn retry_after_ms(&self) -> Option<u64> {
        match self {
            Self::Retryable { retry_after_ms, .. } => *retry_after_ms,
            Self::NonRetryable { .. } => None,
        }
    }
    pub(crate) fn is_retryable(&self) -> bool {
        matches!(self, Self::Retryable { .. })
    }
}

/// Cap jeda Retry-After: hormati provider, tapi jangan gantung turn tanpa
/// batas; jeda tetap bisa dibatalkan user lewat jalur abort yang ada.
pub(crate) const MAX_RETRY_DELAY_MS: u64 = 60_000;

/// Jeda sebelum percobaan berikutnya: backoff eksponensial dari 500ms,
/// dinaikkan ke Retry-After provider bila lebih lama, ter-cap.
pub(crate) fn retry_delay_ms(attempt: usize, class: &RetryClass) -> u64 {
    let backoff = 500u64 << attempt.saturating_sub(1).min(6);
    backoff
        .max(class.retry_after_ms().unwrap_or(0))
        .min(MAX_RETRY_DELAY_MS)
}

/// Status HTTP berdiri sendiri (3 digit, bukan bagian angka lebih
/// panjang). Angka sesudah `:`/`/`/`=`/`?`/`&` adalah port/path/query
/// URL (`http://localhost:400/v1/...?api=401`), bukan status —
/// membacanya sebagai
/// status membunuh retry jaringan untuk baseUrl kustom berport
/// 400/401/503. Status asli dari transport selalu didahului spasi
/// (`Gemini 503 Service Unavailable: ...`).
fn status_code(low: &str) -> Option<u16> {
    let bytes = low.as_bytes();
    let mut i = 0;
    while i + 3 <= bytes.len() {
        if bytes[i].is_ascii_digit()
            && bytes[i + 1].is_ascii_digit()
            && bytes[i + 2].is_ascii_digit()
            && (i == 0
                || (!bytes[i - 1].is_ascii_digit()
                    && !matches!(bytes[i - 1], b':' | b'/' | b'=' | b'?' | b'&')))
            && (i + 3 == bytes.len() || !bytes[i + 3].is_ascii_digit())
        {
            if let Ok(code) = low[i..i + 3].parse::<u16>() {
                if (400..600).contains(&code) {
                    return Some(code);
                }
            }
        }
        i += 1;
    }
    None
}

/// `Retry-After: 30`, `retryDelay: "30s"`, `retry in 12s` -> milidetik.
/// Hanya delay-seconds numerik yang diterima: angka harus langsung sesudah
/// pemisah. Bentuk HTTP-date (`Retry-After: Wed, 21 Oct 2015 07:28:00 GMT`)
/// ditolak (None -> backoff biasa), bukan dibaca sebagai angka pertama yang
/// kebetulan muncul di tanggalnya.
fn parse_retry_after_ms(low: &str) -> Option<u64> {
    for marker in ["retry-after", "retrydelay", "retry in", "try again in"] {
        if let Some(pos) = low.find(marker) {
            let rest = low[pos + marker.len()..]
                .trim_start_matches([' ', ':', '"', '\'', '=']);
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(secs) = digits.parse::<u64>() {
                return Some(secs.saturating_mul(1000));
            }
        }
    }
    None
}

pub(crate) fn classify_provider_error(err: &str) -> RetryClass {
    let low = err.to_ascii_lowercase();
    // Kredit habis menang atas 429: menunggu tidak mengisi saldo.
    if low.contains("insufficient_quota")
        || low.contains("insufficient credit")
        || low.contains("credit balance")
        || low.contains("billing")
        || low.contains("payment required")
    {
        return RetryClass::NonRetryable { label: "credit" };
    }
    match status_code(&low) {
        Some(401) | Some(403) => return RetryClass::NonRetryable { label: "auth" },
        Some(400) | Some(404) | Some(422) => {
            return RetryClass::NonRetryable { label: "request" }
        }
        Some(402) => return RetryClass::NonRetryable { label: "credit" },
        Some(429) => {
            return RetryClass::Retryable {
                label: "rate-limit",
                retry_after_ms: parse_retry_after_ms(&low),
            }
        }
        Some(408) | Some(425) | Some(500) | Some(502) | Some(503) | Some(504)
        | Some(529) => {
            return RetryClass::Retryable {
                label: "provider-transient",
                retry_after_ms: parse_retry_after_ms(&low),
            }
        }
        // Status tak dikenal bukan vonis: jatuh ke cek pesan di bawah
        // (mis. 418 berpesan rate-limit tetap retryable).
        Some(_) | None => {}
    }
    if low.contains("unauthorized")
        || low.contains("invalid api key")
        || low.contains("api key not valid")
        || low.contains("permission denied")
    {
        return RetryClass::NonRetryable { label: "auth" };
    }
    if low.contains("rate limit")
        || low.contains("too many requests")
        || low.contains("overloaded")
        || low.contains("temporarily unavailable")
        || low.contains("resource_exhausted")
    {
        return RetryClass::Retryable {
            label: "rate-limit",
            retry_after_ms: parse_retry_after_ms(&low),
        };
    }
    if low.contains("connection reset")
        || low.contains("connection closed")
        || low.contains("broken pipe")
        || low.contains("timed out")
        || low.contains("timeout")
        || low.contains("error sending request")
        || low.contains("empty response")
        || low.contains("dns")
        || low.contains("network")
    {
        return RetryClass::Retryable {
            label: "network",
            retry_after_ms: parse_retry_after_ms(&low),
        };
    }
    // Tak dikenal: jangan bayar jeda untuk tebakan.
    RetryClass::NonRetryable { label: "unknown" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_and_malformed_never_retry() {
        for e in [
            "Gemini 401 Unauthorized: API key not valid",
            "OpenRouter 403 Forbidden: key disabled",
            "Anthropic 400 Bad Request: malformed tool schema",
        ] {
            assert!(!classify_provider_error(e).is_retryable(), "{e}");
        }
    }

    #[test]
    fn credit_wins_over_429() {
        let c = classify_provider_error("OpenAI 429: insufficient_quota, check billing");
        assert_eq!(c.label(), "credit");
        assert!(!c.is_retryable());
    }

    #[test]
    fn rate_limit_honors_retry_after() {
        let c = classify_provider_error("Gemini 429 Too Many Requests [Retry-After: 30s]");
        assert!(c.is_retryable());
        assert_eq!(c.retry_after_ms(), Some(30_000));
        assert_eq!(retry_delay_ms(1, &c), 30_000);
        let capped = classify_provider_error("Gemini 429 [Retry-After: 3600s]");
        assert_eq!(retry_delay_ms(1, &capped), MAX_RETRY_DELAY_MS);
    }

    #[test]
    fn retry_after_http_date_is_not_misparsed_as_seconds() {
        // HTTP-date sah menurut RFC 9110, tapi parser ini hanya menerima
        // delay-seconds numerik; tanggalnya tidak boleh terbaca sebagai
        // "21 detik" dari angka hari.
        let c = classify_provider_error(
            "Gemini 503 Service Unavailable [Retry-After: Wed, 21 Oct 2015 07:28:00 GMT]",
        );
        assert!(c.is_retryable());
        assert_eq!(c.retry_after_ms(), None);
        assert_eq!(retry_delay_ms(1, &c), 500);
        // Numerik tetap dihormati di semua ejaan marker.
        for (e, ms) in [
            ("Gemini 429 [Retry-After: 30]", 30_000),
            ("Gemini 429 retryDelay: \"12s\"", 12_000),
            ("Gemini 429, retry in 7s", 7_000),
        ] {
            assert_eq!(classify_provider_error(e).retry_after_ms(), Some(ms), "{e}");
        }
    }

    #[test]
    fn transient_and_network_retry_with_backoff() {
        for e in ["Gemini 503 Service Unavailable", "error sending request: connection reset"] {
            let c = classify_provider_error(e);
            assert!(c.is_retryable(), "{e}");
            assert_eq!(retry_delay_ms(1, &c), 500);
            assert_eq!(retry_delay_ms(2, &c), 1000);
        }
    }

    #[test]
    fn localhost_port_is_not_a_status_code() {
        // Port baseUrl kustom bukan status HTTP: 400/401/403/503 sebagai
        // port tidak boleh membunuh atau salah-label retry jaringan.
        for port in [400, 401, 403, 503, 11434] {
            let e = format!(
                "error sending request for url (http://localhost:{port}/v1/chat/completions)"
            );
            let c = classify_provider_error(&e);
            assert!(c.is_retryable(), "{e}");
            assert_eq!(c.label(), "network", "{e}");
        }
        // Angka path URL juga bukan status.
        let c = classify_provider_error(
            "error sending request for url (http://127.0.0.1:11434/v1/503/chat)",
        );
        assert_eq!(c.label(), "network");
        // Query URL bukan status: ?api=401 / ?x=503 tidak mengubah kelas.
        for q in ["?api=401", "?x=503", "?a=1&b=403"] {
            let e = format!(
                "error sending request for url (http://localhost:11434/v1/chat{q})"
            );
            let c = classify_provider_error(&e);
            assert_eq!(c.label(), "network", "{e}");
        }
        // Status asli (didahului spasi) tetap terbaca persis.
        assert_eq!(classify_provider_error("Gemini 503 Service Unavailable").label(), "provider-transient");
        assert!(!classify_provider_error("Gemini 401 Unauthorized").is_retryable());
        // Status tak dikenal jatuh ke cek pesan, bukan vonis request.
        assert!(classify_provider_error("Provider 418: rate limit exceeded").is_retryable());
        assert!(!classify_provider_error("Provider 501 Not Implemented").is_retryable());
    }

    #[test]
    fn unknown_and_embedded_digits_do_not_retry() {
        assert!(!classify_provider_error("aneh sekali").is_retryable());
        // 429 di dalam angka lebih panjang bukan status.
        assert!(!classify_provider_error("token 14290 habis").is_retryable());
    }
}
