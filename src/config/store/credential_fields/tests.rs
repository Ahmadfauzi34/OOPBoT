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

#[test]
fn credential_field_pattern_formal69_grid() {
    // Kandidat formal #69 partisi builder kedua + seed/cert
    // materi: semua kredensial, termasuk varian sufiks/jamak.
    for name in [
        "seedPhrase",
        "mnemonic",
        "sshKey",
        "recoveryCode",
        "licenseKey",
        "connectionString",
        "seed",
        "cert",
        "walletSeedPhrase",
        "seedPhrases",
        "mnemonicPhrase",
        "walletMnemonic",
        "userSshKey",
        "sshKeys",
        "ssh_key",
        "backupRecoveryCode",
        "recoveryCodes",
        "appLicenseKey",
        "licenceKey",
        "dbConnectionString",
        "connectionStrings",
        "connection-string",
        "walletSeed",
        "recoverySeed",
        "privateSeed",
        "certs",
        "clientCert",
        "serverCert",
        "tlsCert",
        "sslCert",
        "certificate",
        "clientCertificate",
        "certificates",
    ] {
        assert!(is_credential_field(name), "{name} harus kredensial");
    }
    // Penunjuk/metadata + penangkal generik: semua tetap aman.
    // keyId penunjuk, bukan materi; concert bukan cert.
    for name in [
        "keyId",
        "licenseKeyId",
        "sshKeyFingerprint",
        "sshPublicKey",
        "certId",
        "certExpiry",
        "certName",
        "certificateExpiry",
        "seedId",
        "seedCount",
        "seeded",
        "concert",
        "caCert",
        "caCertificate",
        "licenseId",
        "licenseType",
        "recoveryEmail",
        "recoveryCodeCount",
        "connectionId",
        "connectionStringName",
        "mnemonicCount",
        "seedPhraseHint",
        "statusCode",
        "countryCode",
    ] {
        assert!(!is_credential_field(name), "{name} harus aman");
    }
    // Field JSON kandidat terstrip, penunjuk aman utuh.
    let mut v = serde_json::json!({
        "seedPhrase": "x",
        "connectionString": "y",
        "keyId": "k1",
        "note": "z"
    });
    strip_credential_fields(&mut v);
    assert_eq!(v, serde_json::json!({"keyId": "k1", "note": "z"}));
}

#[test]
fn credential_field_pattern_formal78_grid() {
    // Sisa kandidat formal #78: semua kredensial.
    for name in [
        "recoveryPhrase",
        "gpgKey",
        "pgpKey",
        "keystore",
        "keyPair",
        "activationKey",
        "productKey",
        "serialKey",
        "databaseUrl",
        "dsn",
        "pem",
        "otpCode",
        "mfaCode",
        "verificationCode",
        "securityCode",
        "backupCode",
        "magicLink",
        "inviteCode",
        "twoFactorCode",
        "authCode",
        "loginCode",
        "resetCode",
        "certFile",
        "seedFile",
        "mnemonicFile",
        "pemFile",
        // Varian sufiks/jamak/majemuk.
        "walletRecoveryPhrase",
        "userGpgKey",
        "myKeystore",
        "privateKeyPair",
        "appActivationKey",
        "prodDatabaseUrl",
        "dbDsn",
        "certPem",
        "keyPem",
        "otpCodes",
        "backupCodes",
        "tlsCertFile",
        "gpgKeys",
        "dsns",
        "pems",
        "mfaCodes",
        "magicLinks",
        "certFiles",
    ] {
        assert!(is_credential_field(name), "{name} harus kredensial");
    }
    // Metadata/penunjuk + keputusan nonce/salt/csrf aman.
    for name in [
        "recoveryPhraseHint",
        "gpgKeyId",
        "pgpPublicKey",
        "keystoreType",
        "publicKeyPair",
        "keyPairId",
        "activationKeyId",
        "productId",
        "serialNumber",
        "databaseHost",
        "dsnName",
        "pemName",
        "otpCodeCount",
        "verificationCodeExpiry",
        "magicLinkExpiry",
        "inviteCodeCount",
        "certFileName",
        "seedFileName",
        "walletAddress",
        "nonce",
        "salt",
        "csrf",
        "xsrf",
        "encryptionSalt",
        "passwordSalt",
        "keyId",
        "concert",
        "caCertificate",
        "statusCode",
        "countryCode",
        "primaryKey",
        "monkey",
        "publicKey",
        "baseUrl",
    ] {
        assert!(!is_credential_field(name), "{name} harus aman");
    }
    // Varian token dari yang diputuskan aman tetap tertangkap.
    assert!(is_credential_field("csrfToken"));
    let mut v = serde_json::json!({
        "databaseUrl": "x",
        "otpCode": "y",
        "nonce": "n1",
        "note": "z"
    });
    strip_credential_fields(&mut v);
    assert_eq!(v, serde_json::json!({"nonce": "n1", "note": "z"}));
}

#[test]
fn credential_field_formal79_grid() {
    for name in [
        "tokenFile", "secretFile", "passwordFile",
        "serviceAccountKey", "serviceAccountJson",
        "credentialsJson", "keyJson", "authJson",
        "truststore", "jks", "pkcs12", "p12", "keytab",
        "passkey", "passkeys", "xprv", "githubPat",
        "clientAssertion", "samlAssertion",
        "kerberosTicket", "sessionTicket", "tokenFiles",
        "credentialsJsons", "keyJsons", "authJsons",
        "serviceAccountJsons", "githubPats",
        "clientAssertions", "samlAssertions",
        "kerberosTickets", "sessionTickets", "xprvs",
        "pkcs12s", "tlsP12", "clientP12", "userPasskey",
    ] {
        assert!(is_credential_field(name), "{name}");
    }
    for name in [
        "der", "crt", "cer", "hdKey", "xpub",
        "signingKeyId", "passwordPolicy", "tokenExpiry",
        "vaultPath", "secretPath", "monkey", "statusCode",
        "step12", "group12", "monkeyJson", "bypassKey",
    ] {
        assert!(!is_credential_field(name), "{name}");
    }
}
