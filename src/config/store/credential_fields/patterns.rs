//! Formal #79 names: one table, name + class.

// (name, exact-only, strip-only pointer)
const NAMES: &[(&str, bool, bool)] = &[
    ("tokenfile", false, true), ("tokenfiles", false, true),
    ("secretfile", false, true), ("secretfiles", false, true),
    ("passwordfile", false, true), ("passwordfiles", false, true),
    ("serviceaccountkey", false, false),
    ("serviceaccountkeys", false, false),
    ("serviceaccountjson", false, true),
    ("serviceaccountjsons", false, true),
    ("credentialsjson", false, true),
    ("credentialsjsons", false, true),
    ("truststore", false, true), ("truststores", false, true),
    ("keytab", false, true), ("keytabs", false, true),
    ("xprv", false, false), ("xprvs", false, false),
    ("githubpat", false, false), ("githubpats", false, false),
    ("clientassertion", false, false),
    ("clientassertions", false, false),
    ("samlassertion", false, false),
    ("samlassertions", false, false),
    ("kerberosticket", false, false),
    ("kerberostickets", false, false),
    ("sessionticket", false, false),
    ("sessiontickets", false, false),
    ("tlsp12", false, true), ("clientp12", false, true),
    ("serverp12", false, true), ("truststorejks", false, true),
    ("keystorejks", false, true),
    ("userpasskey", false, false), ("userpasskeys", false, false),
    // Exact only: free suffixes catch step12, monkeyjson,
    // bypasskey. Public der/crt/cer, hdKey, xpub stay safe.
    ("jks", true, true), ("pkcs12", true, true),
    ("pkcs12s", true, true), ("p12", true, true),
    ("keyjson", true, true), ("keyjsons", true, true),
    ("authjson", true, true), ("authjsons", true, true),
    ("passkey", true, false), ("passkeys", true, false),
];

fn matches(normalized: &str, name: &str, exact: bool) -> bool {
    if exact {
        normalized == name
    } else {
        normalized.ends_with(name)
    }
}

pub(super) fn is_formal79_field(normalized: &str) -> bool {
    NAMES
        .iter()
        .any(|(name, exact, _)| matches(normalized, name, *exact))
}

pub(super) fn is_strip_only_field(normalized: &str) -> bool {
    NAMES.iter().any(|(name, exact, strip_only)| {
        *strip_only && matches(normalized, name, *exact)
    })
}
