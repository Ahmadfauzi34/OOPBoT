//! Formal #79 suffixes and strip-only names.

const SUFFIXES: &[&str] = &[
    "tokenfile", "tokenfiles", "secretfile", "secretfiles",
    "passwordfile", "passwordfiles", "serviceaccountkey",
    "serviceaccountkeys", "serviceaccountjson",
    "serviceaccountjsons", "credentialsjson",
    "credentialsjsons", "truststore", "truststores",
    "keytab", "keytabs", "xprv", "xprvs", "githubpat",
    "githubpats", "clientassertion", "clientassertions",
    "samlassertion", "samlassertions", "kerberosticket",
    "kerberostickets", "sessionticket", "sessiontickets",
    "tlsp12", "clientp12", "serverp12", "truststorejks",
    "keystorejks", "userpasskey", "userpasskeys",
];

// Exact only: free suffixes catch step12, monkeyjson,
// bypasskey. Public der/crt/cer, hdKey, xpub stay safe.
const EXACT: &[&str] = &[
    "jks", "pkcs12", "pkcs12s", "p12", "keyjson", "keyjsons",
    "authjson", "authjsons", "passkey", "passkeys",
];

pub(super) fn is_formal79_field(normalized: &str) -> bool {
    EXACT.contains(&normalized)
        || SUFFIXES.iter().any(|s| normalized.ends_with(s))
}

// File/format pointers: strip, never harvest as a key.
const STRIP_ONLY: &[&str] = &[
    "tokenfile", "tokenfiles", "secretfile", "secretfiles",
    "passwordfile", "passwordfiles", "serviceaccountjson",
    "serviceaccountjsons", "credentialsjson",
    "credentialsjsons", "truststore", "truststores",
    "keytab", "keytabs", "tlsp12", "clientp12", "serverp12",
    "truststorejks", "keystorejks",
];
const STRIP_ONLY_EXACT: &[&str] = &[
    "jks", "pkcs12", "pkcs12s", "p12", "keyjson", "keyjsons",
    "authjson", "authjsons",
];

pub(super) fn is_strip_only_field(normalized: &str) -> bool {
    STRIP_ONLY_EXACT.contains(&normalized)
        || STRIP_ONLY.iter().any(|s| normalized.ends_with(s))
}
