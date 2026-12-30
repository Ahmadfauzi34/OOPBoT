//! Policy field kredensial + sanitasi URL: pola nama
//! ternormalisasi, strip rekursif, buang userinfo/query sensitif.

use serde_json::Value;

/// Nama field kredensial dinilai dari pola nama ternormalisasi
/// (huruf kecil, `_`/`-`/`.` dibuang), bukan daftar persis saja:
/// sufiks `apikey` menangkap `tavilyApiKey`/`api_key`/`ApiKey`,
/// sufiks token/secret/password/credential menangkap varian
/// `bearerToken`/`clientSecret`/`credentials`. Batas jujurnya:
/// rahasia di field bernama netral (mis. `note`) tidak dinilai —
/// karena itu backup juga mengecualikan berkas kredensial dan
/// `conflicts/` di kedalaman berapa pun, bukan hanya strip ini.
pub(super) fn is_credential_field(name: &str) -> bool {
    // Nama ter-encode berlapis dinilai bentuk akhirnya:
    // `%2561piKey` adalah apiKey, bukan nama netral.
    let decoded = percent_decode_repeated(name);
    let n: String = decoded
        .chars()
        .filter(|c| *c != '_' && *c != '-' && *c != '.')
        .flat_map(|c| c.to_lowercase())
        .collect();
    matches!(
        n.as_str(),
        "apikey"
            | "scannedapikey"
            | "scannedkeyfingerprint"
            | "token"
            | "accesstoken"
            | "access"
            | "key"
            | "refreshtoken"
            | "secret"
            | "password"
            | "authorization"
            | "bearer"
            | "credential"
            | "credentials"
            | "privatekey"
            | "auth"
    ) || n.ends_with("apikey")
        || n.ends_with("token")
        || n.ends_with("secret")
        || n.ends_with("password")
        || n.ends_with("credential")
        || n.ends_with("credentials")
        || n.ends_with("privatekey")
        // Bentuk jamak + nama lazim lain: apiKeys/tokens/secrets,
        // passwd/pwd (termasuk userPwd), cookie/cookies/session
        // (termasuk sessionCookie, sessionId/session_id).
        || n.ends_with("apikeys")
        || n.ends_with("tokens")
        || n.ends_with("secrets")
        || n.ends_with("passwords")
        || n.ends_with("privatekeys")
        || matches!(n.as_str(), "passwd" | "pwd" | "cookie" | "session")
        || n.ends_with("passwd")
        || n.ends_with("pwd")
        || n.ends_with("cookie")
        || n.ends_with("cookies")
        || n.ends_with("sessionid")
        // Sufiks eksplisit daftar formal #60 (bukan generik
        // `*key`: monkey/keyboard tetap aman): secretKey,
        // accessKeyId/aws_secret_access_key, encryptionKey,
        // signingKey, sessionKey, passphrase.
        || n.ends_with("secretkey")
        || n.ends_with("accesskey")
        || n.ends_with("accesskeyid")
        || n.ends_with("encryptionkey")
        || n.ends_with("signingkey")
        || n.ends_with("sessionkey")
        || n.ends_with("passphrase")
        || n.ends_with("passphrases")
        // Nama rahasia plausibel formal #68: masterKey,
        // passcode, myBearer, header otorisasi, nilai
        // cookie, jawaban rahasia, path berkas kunci/
        // kredensial. Bukan generik header/cookie-awalan:
        // contentTypeHeader/cookieJar tetap netral.
        || n.ends_with("masterkey")
        || n.ends_with("masterkeys")
        || n.ends_with("passcode")
        || n.ends_with("passcodes")
        || n.ends_with("bearer")
        || n.ends_with("authheader")
        || n.ends_with("authorizationheader")
        || n.ends_with("cookievalue")
        || n.ends_with("secretanswer")
        || n.ends_with("securityanswer")
        || n.ends_with("credentialsfile")
        || n.ends_with("credentialfile")
        || n.ends_with("keyfile")
        // Ambigu diputuskan sempit (persis + sufiks):
        // pin/otp/jwt/oauth2 rahasia, metadata
        // pinnedVersion/jwtExpiry/oauth2Enabled aman.
        || matches!(n.as_str(), "oauth" | "refresh" | "pin" | "otp" | "jwt" | "oauth2")
        || n.ends_with("pin")
        || n.ends_with("otp")
        || n.ends_with("jwt")
        || n.ends_with("oauth2")
}

/// URL config bisa membawa kredensial tertanam
/// (`https://user:pass@host/?api_key=…`): buang userinfo dan
/// parameter query sensitif, sisanya dipertahankan.
fn sanitize_param_pairs(raw: &str) -> String {
    // Pemisah parameter bisa `&` atau `;` (fragment OAuth
    // `#state=ok;access_token=…`): nilai keduanya, pemisah
    // pasangan yang dipertahankan tidak diubah.
    let mut segments: Vec<(&str, Option<char>)> = Vec::new();
    let mut start = 0;
    for (i, c) in raw.char_indices() {
        if c == '&' || c == ';' {
            segments.push((&raw[start..i], Some(c)));
            start = i + c.len_utf8();
        }
    }
    segments.push((&raw[start..], None));
    let kept: Vec<(&str, Option<char>)> = segments
        .into_iter()
        .filter(|(pair, _)| {
            let key = pair.split('=').next().unwrap_or("");
            // Nama persen-terkode dinilai sesudah decode:
            // `api%5Fkey=` adalah api_key, bukan nama netral.
            !is_credential_field(&percent_decode(key))
        })
        .collect();
    let mut out = String::new();
    for (i, (pair, delim)) in kept.iter().enumerate() {
        out.push_str(pair);
        if i + 1 < kept.len() {
            out.push(delim.unwrap_or('&'));
        }
    }
    out
}

/// Decode sampai stabil, bound 8 lapis: tiap decode yang
/// mengubah memperpendek nama, malformed stabil apa adanya.
fn percent_decode_repeated(raw: &str) -> String {
    let mut cur = raw.to_string();
    for _ in 0..8 {
        let next = percent_decode(&cur);
        if next == cur {
            break;
        }
        cur = next;
    }
    cur
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let decoded = if bytes[i] == b'%' && i + 2 < bytes.len() {
            match (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                (Some(hi), Some(lo)) => Some((hi * 16 + lo) as u8),
                _ => None,
            }
        } else {
            None
        };
        if let Some(byte) = decoded {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(super) fn sanitize_url_string(raw: &str) -> String {
    // Scheme-relative `//user:pass@host/?secretKey=…` membawa
    // kredensial yang sama tanpa skema; nilai sama.
    let (scheme, rest) = if let Some(rest) = raw.strip_prefix("//") {
        ("//", rest)
    } else {
        let Some(scheme_end) = raw.find("://") else {
            return raw.to_string();
        };
        raw.split_at(scheme_end + 3)
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(authority_end);
    let authority = match authority.rfind('@') {
        Some(at) => &authority[at + 1..],
        None => authority,
    };
    let tail = match tail.split_once('?') {
        Some((path, query)) => {
            let (query, fragment) = match query.split_once('#') {
                Some((q, f)) => (q, Some(f)),
                None => (query, None),
            };
            let kept = sanitize_param_pairs(query);
            let mut out = path.to_string();
            if !kept.is_empty() {
                out.push('?');
                out.push_str(&kept);
            }
            if let Some(f) = fragment {
                // Fragment bisa membawa token OAuth
                // (#access_token=…): nilai sama seperti query.
                let kept_frag = sanitize_param_pairs(f);
                if !kept_frag.is_empty() {
                    out.push('#');
                    out.push_str(&kept_frag);
                }
            }
            out
        }
        None => match tail.split_once('#') {
            Some((path, fragment)) => {
                let kept_frag = sanitize_param_pairs(fragment);
                if kept_frag.is_empty() {
                    path.to_string()
                } else {
                    format!("{}#{}", path, kept_frag)
                }
            }
            None => tail.to_string(),
        },
    };
    format!("{}{}{}", scheme, authority, tail)
}

/// Buang field kredensial duplikat secara rekursif. auth.json
/// (0o600) satu-satunya sumber kunci provider; models/settings
/// staged backup tidak menyimpan salinannya. Pengecualian:
/// penanda keyless `no-api-key` bukan kredensial. Objek `auth`
/// yang masih punya isi non-kredensial dipertahankan sesudah
/// isinya dibersihkan; string URL dibersihkan userinfo/query-nya.
pub(crate) fn strip_credential_fields(value: &mut Value) {
    match value {
        Value::Object(obj) => {
            let keys: Vec<String> = obj.keys().cloned().collect();
            for k in keys {
                let remove = {
                    let v = &obj[&k];
                    is_credential_field(&k)
                        && v.as_str() != Some("no-api-key")
                        && !(k.eq_ignore_ascii_case("auth") && v.is_object())
                };
                if remove {
                    obj.remove(&k);
                } else if let Some(v) = obj.get_mut(&k) {
                    strip_credential_fields(v);
                    if k.eq_ignore_ascii_case("auth") && v.as_object().is_some_and(|o| o.is_empty())
                    {
                        obj.remove(&k);
                    }
                }
            }
        }
        Value::Array(items) => {
            for v in items {
                strip_credential_fields(v);
            }
        }
        Value::String(text) => {
            *text = sanitize_url_string(text);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{is_credential_field, sanitize_url_string, strip_credential_fields};

    #[test]
    fn credential_field_pattern_formal68_grid() {
        // Kandidat formal #68 + pemisah titik: semua kredensial.
        for name in [
            "masterKey",
            "passcode",
            "pin",
            "otp",
            "myBearer",
            "authHeader",
            "authorizationHeader",
            "cookieValue",
            "jwt",
            "oauth2",
            "secretAnswer",
            "credentialsFile",
            "keyFile",
            "api.key",
            // Varian persis/sufiks keputusan ambigu.
            "userPin",
            "totp",
            "accessJwt",
            "providerOauth2",
            "securityAnswer",
            "credentialFile",
        ] {
            assert!(is_credential_field(name), "{name} harus kredensial");
        }
        // Nama aman + metadata penangkal: semua tetap aman.
        for name in [
            "primaryKey",
            "sortKey",
            "monkey",
            "keyboard",
            "publicKey",
            "tokenCount",
            "passwordHash",
            "apiKeyId",
            "secretId",
            "clientId",
            "keyFingerprint",
            "scannedKeyFingerprint2",
            "pinnedVersion",
            "pinCount",
            "jwtExpiry",
            "oauth2Enabled",
            "keyFileName",
            "cookieJar",
            "contentTypeHeader",
        ] {
            assert!(!is_credential_field(name), "{name} harus aman");
        }
    }
    #[test]
    fn credential_field_percent_decode_repeated() {
        // Encode 1/2/3 lapis nama kredensial: semua terstrip.
        for name in ["%61piKey", "%2561piKey", "%252561piKey", "api%252Dkey", "api%25252Dkey"] {
            assert!(is_credential_field(name), "{name} harus kredensial");
        }
        // Nama aman ter-encode + malformed: tetap aman/utuh.
        for name in ["%70rimaryKey", "%6donkey", "%zz", "%2", "100%", "note%25"] {
            assert!(!is_credential_field(name), "{name} harus aman");
        }
        // Field JSON + parameter URL ganda terstrip, nilai sah utuh.
        let mut v = serde_json::json!({"%2561piKey": "x", "note": "y"});
        strip_credential_fields(&mut v);
        assert_eq!(v, serde_json::json!({"note": "y"}));
        assert_eq!(
            sanitize_url_string("https://h/?%2561piKey=x&note=a%2520b"),
            "https://h/?note=a%2520b"
        );
    }
}
