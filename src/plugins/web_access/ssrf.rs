//! Anti-SSRF untuk `fetch_page` (plan pengoptimalan PR 6): URL yang dipilih
//! agen dinilai sebelum connect — skema http/https saja, kredensial di URL
//! ditolak, literal privat/loopback/link-local/mapped/ejaan numerik ditolak,
//! `.local` dan hostname telanjang ditolak, hostname di-resolve sendiri dan
//! SEMUA A/AAAA dinilai publik sebelum connect, lalu connect dipin ke IP
//! ternilai itu (Host/SNI tetap nama asli) supaya DNS tidak bisa berganti
//! antara penilaian dan connect (anti-TOCTOU). Redirect dicek ulang per hop
//! di pemanggil. Ini mengoptimalkan fetch yang ada, bukan rem baru: GET
//! publik normal lolos seperti sebelumnya.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// IP publik = bukan privat, loopback, link-local, unspecified, multicast,
/// broadcast, dokumentasi, CGNAT, atau reserved. IPv4-mapped IPv6 dinilai
/// dari IPv4 di dalamnya.
pub(crate) fn ip_is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => ipv4_is_public(v4),
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return ipv4_is_public(mapped);
            }
            ipv6_is_public(v6)
        }
    }
}

fn ipv4_is_public(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(a == 0 // 0.0.0.0/8 "this host"
        || a == 10 // privat
        || a == 127 // loopback
        || (a == 172 && (16..=31).contains(&b)) // privat
        || (a == 192 && b == 168) // privat
        || (a == 169 && b == 254) // link-local
        || (a == 100 && (64..=127).contains(&b)) // CGNAT 100.64/10
        || (a == 192 && b == 0 && c == 0) // 192.0.0.0/24 IETF special
        || (a == 192 && b == 0 && c == 2) // TEST-NET-1
        || (a == 198 && b == 51 && c == 100) // TEST-NET-2
        || (a == 203 && b == 0 && c == 113) // TEST-NET-3
        || (a == 198 && (b == 18 || b == 19)) // benchmarking
        || a >= 224) // multicast + reserved + broadcast
}

fn ipv6_is_public(ip: Ipv6Addr) -> bool {
    let seg = ip.segments();
    !(ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (seg[0] & 0xfe00) == 0xfc00 // fc00::/7 unique-local
        || (seg[0] & 0xffc0) == 0xfe80 // fe80::/10 link-local
        || (seg[0] == 0x2001 && seg[1] == 0x0db8) // dokumentasi
        || seg[0] == 0x0100 && (seg[1] & 0xff00) == 0 // 100::/64 discard-only (kasar)
        || (seg[0] & 0xe000) != 0x2000) // di luar global unicast 2000::/3
}

/// Host yang ejaannya numerik tapi bukan dotted-quad kanonis
/// (`2130706433`, `0x7f000001`, `0177.0.0.1`, `127.1`): parser URL
/// menormalkannya jadi IP, jadi ejaan aslinya harus dinilai di sini.
fn is_noncanonical_numeric_host(host: &str) -> bool {
    let h = host.trim_end_matches('.');
    if h.parse::<Ipv4Addr>().is_ok() {
        return false; // dotted-quad kanonis, dinilai sebagai IP
    }
    let numeric_like = h
        .split('.')
        .all(|part| {
            !part.is_empty()
                && (part.chars().all(|c| c.is_ascii_digit())
                    || part
                        .strip_prefix("0x")
                        .or_else(|| part.strip_prefix("0X"))
                        .is_some_and(|hex| {
                            !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit())
                        }))
        });
    numeric_like && h.chars().next().is_some_and(|c| c.is_ascii_digit())
}

/// Nilai sintaks URL sebelum DNS. `Err(sebab)` sebab pendek untuk receipt.
/// Ejaan host persis seperti tertulis di URL mentah (parser menormalkan
/// `2130706433` jadi `127.0.0.1`, jadi ejaan asli hanya ada di teks mentah).
pub(crate) fn raw_host_spelling(raw: &str) -> Option<&str> {
    let after_scheme = raw.split("://").nth(1)?;
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()?
        .rsplit('@')
        .next()?;
    if let Some(rest) = authority.strip_prefix('[') {
        return rest.split(']').next();
    }
    Some(authority.split(':').next()?)
}

pub(crate) fn validate_url_syntax(
    url: &reqwest::Url,
    raw_host: Option<&str>,
) -> Result<(), &'static str> {
    match url.scheme() {
        "http" | "https" => {}
        _ => return Err("skema-bukan-http"),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("kredensial-di-url");
    }
    let host_str = url.host_str().ok_or("host-kosong")?;
    let bare = host_str.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        if is_noncanonical_numeric_host(raw_host.unwrap_or(host_str)) {
            return Err("ejaan-numerik-nonkanonis");
        }
        if !ip_is_public(ip) {
            return Err("ip-nonpublik");
        }
        return Ok(());
    }
    let d = host_str.trim_end_matches('.').to_ascii_lowercase();
    if is_noncanonical_numeric_host(&d) {
        return Err("ejaan-numerik-nonkanonis");
    }
    if d == "localhost" || d.ends_with(".localhost") || d.ends_with(".local") {
        return Err("host-lokal");
    }
    if !d.contains('.') {
        return Err("hostname-telanjang");
    }
    Ok(())
}

/// Semua hasil resolve harus publik; satu saja nonpublik = tolak sebelum
/// connect (round-robin DNS tidak boleh menyelundupkan alamat lokal).
pub(crate) fn validate_resolved(addrs: &[SocketAddr]) -> Result<SocketAddr, &'static str> {
    if addrs.is_empty() {
        return Err("dns-kosong");
    }
    if addrs.iter().any(|a| !ip_is_public(a.ip())) {
        return Err("dns-ke-nonpublik");
    }
    Ok(addrs[0])
}

/// Resolve hostname sendiri lalu nilai; kembalikan alamat untuk dipin.
/// Literal IP publik tidak butuh pin (`None`).
pub(crate) async fn resolve_and_pin(
    url: &reqwest::Url,
    raw_host: Option<&str>,
) -> Result<Option<(String, SocketAddr)>, &'static str> {
    validate_url_syntax(url, raw_host)?;
    let host_str = url.host_str().ok_or("host-kosong")?;
    if host_str.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>().is_ok() {
        return Ok(None);
    }
    let port = url
        .port()
        .unwrap_or(if url.scheme() == "https" { 443 } else { 80 });
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host_str, port))
        .await
        .map_err(|_| "dns-gagal")?
        .collect();
    let pinned = validate_resolved(&addrs)?;
    Ok(Some((host_str.to_string(), pinned)))
}

/// Redirect tidak boleh menurunkan https ke http.
pub(crate) fn validate_redirect(
    from: &reqwest::Url,
    to: &reqwest::Url,
    raw_location: &str,
) -> Result<(), &'static str> {
    if from.scheme() == "https" && to.scheme() == "http" {
        return Err("downgrade-https-http");
    }
    // Location relatif tidak membawa host baru; host tujuan warisan `from`
    // yang sudah ternilai di hop sebelumnya.
    let raw_host = if raw_location.contains("://") {
        raw_host_spelling(raw_location)
    } else {
        None
    };
    validate_url_syntax(to, raw_host)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(raw: &str) -> Result<(), &'static str> {
        validate_url_syntax(&reqwest::Url::parse(raw).unwrap(), raw_host_spelling(raw))
    }

    #[test]
    fn public_urls_pass_private_spellings_rejected() {
        assert!(check("https://example.com/artikel").is_ok());
        assert!(check("http://8.8.8.8/dns").is_ok());
        assert!(check("https://[2606:4700:4700::1111]/").is_ok());
        for (url, sebab) in [
            ("http://127.0.0.1/admin", "ip-nonpublik"),
            ("http://10.0.0.5/", "ip-nonpublik"),
            ("http://172.16.0.1/", "ip-nonpublik"),
            ("http://192.168.1.1/", "ip-nonpublik"),
            ("http://169.254.169.254/latest/meta-data", "ip-nonpublik"),
            ("http://100.64.0.1/", "ip-nonpublik"),
            ("http://[::1]/", "ip-nonpublik"),
            ("http://[::ffff:7f00:1]/", "ip-nonpublik"),
            ("http://[fe80::1]/", "ip-nonpublik"),
            ("http://[fd00::1]/", "ip-nonpublik"),
            ("http://2130706433/", "ejaan-numerik-nonkanonis"),
            ("http://0x7f000001/", "ejaan-numerik-nonkanonis"),
            ("http://0177.0.0.1/", "ejaan-numerik-nonkanonis"),
            ("http://127.1/", "ejaan-numerik-nonkanonis"),
            ("http://printer.local/", "host-lokal"),
            ("http://localhost:8080/", "host-lokal"),
            ("http://intranet/", "hostname-telanjang"),
            ("https://user:pass@example.com/", "kredensial-di-url"),
            ("file:///etc/passwd", "skema-bukan-http"),
        ] {
            assert_eq!(check(url), Err(sebab), "{url}");
        }
    }

    #[test]
    fn resolved_mixed_public_and_private_rejected() {
        let public: SocketAddr = "93.184.216.34:443".parse().unwrap();
        let private: SocketAddr = "127.0.0.1:443".parse().unwrap();
        assert_eq!(validate_resolved(&[public]), Ok(public));
        assert_eq!(
            validate_resolved(&[public, private]),
            Err("dns-ke-nonpublik")
        );
        assert_eq!(validate_resolved(&[]), Err("dns-kosong"));
    }

    #[test]
    fn redirect_downgrade_and_private_hop_rejected() {
        let from = reqwest::Url::parse("https://example.com/a").unwrap();
        let down = reqwest::Url::parse("http://example.com/b").unwrap();
        assert_eq!(validate_redirect(&from, &down, "http://example.com/b"), Err("downgrade-https-http"));
        let priv_hop = reqwest::Url::parse("https://192.168.1.1/b").unwrap();
        assert_eq!(validate_redirect(&from, &priv_hop, "https://192.168.1.1/b"), Err("ip-nonpublik"));
        let ok = reqwest::Url::parse("https://example.org/b").unwrap();
        assert!(validate_redirect(&from, &ok, "https://example.org/b").is_ok());
    }
}
