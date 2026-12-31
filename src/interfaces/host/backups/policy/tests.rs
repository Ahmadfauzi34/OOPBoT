use super::*;

#[test]
fn policy_seam_validate_credential_and_delete_list() {
    let root = std::env::temp_dir().join(format!(
        "oopbot-policy-seam-{}",
        std::process::id()
    ));
    let config = root.join("config");
    std::fs::create_dir_all(backups_dir(&config)).unwrap();
    // Nama sah lolos, traversal/dotfile/ekstensi salah ditolak.
    assert!(validate_backup_path(&config, "oopbot-config-x.tar.gz").is_ok());
    for bad in ["", ".hidden.tar.gz", "../evil.tar.gz", "a/b.tar.gz", "x.zip"] {
        let err = validate_backup_path(&config, bad).unwrap_err();
        assert_eq!(err["code"], "bad_name", "{bad}");
    }
    // Policy nama kredensial: varian tertangkap, berkas biasa lolos.
    for name in ["auth.json", ".ENV.local", "token.json", "id_rsa", "x.pem", "settings.json.bak"] {
        assert!(is_credential_file_name(name), "{name}");
    }
    for name in ["settings.json", "models.json", "notes.md"] {
        assert!(!is_credential_file_name(name), "{name}");
    }
    // List kosong jujur, delete tak-ada ok, delete ada menghapus.
    let listed = handle_list_backups(&config);
    assert_eq!(listed["data"]["backups"].as_array().unwrap().len(), 0);
    let gone = handle_backup_delete(&config, &json!({ "name": "nope.tar.gz" }));
    assert_eq!(gone["ok"], true);
    let archive = backups_dir(&config).join("oopbot-config-x.tar.gz");
    std::fs::write(&archive, b"not-a-tar").unwrap();
    let listed = handle_list_backups(&config);
    assert_eq!(listed["data"]["backups"][0]["name"], "oopbot-config-x.tar.gz");
    assert!(listed["data"]["backups"][0]["error"].is_string());
    assert_eq!(listed["data"]["backups"][0]["credentialsBoundState"], "unreadable");
    let deleted = handle_backup_delete(&config, &json!({ "name": "oopbot-config-x.tar.gz" }));
    assert_eq!(deleted["ok"], true);
    assert!(!archive.exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn credential_file_name_debt_grid() {
    // Debt berkas policy: semua kredensial, huruf besar ikut.
    for name in [
        "id_ecdsa",
        "id_dsa",
        "id_ecdsa_sk",
        "id_ed25519_sk",
        "ID_ECDSA",
        "cert.p12",
        "cert.P12",
        "store.pfx",
        "vault.kdbx",
        "app.keystore",
        "app.jks",
        "krb5.keytab",
        "putty.ppk",
        "prod.env",
        "PROD.ENV",
        "staging.env",
        "prod.envrc",
        "passwords.txt",
        "password.txt",
        ".netrc",
        ".npmrc",
        ".pypirc",
        ".git-credentials",
        "kubeconfig",
        // Lama tetap tertangkap (monoton).
        "auth.json",
        ".env",
        ".env.local",
        "secret.json",
        "x.pem",
        "x.key",
        "settings.json.bak",
    ] {
        assert!(is_credential_file_name(name), "{name} harus kredensial");
    }
    // Berkas biasa/publik/templat tetap lolos.
    for name in [
        "settings.json",
        "models.json",
        "notes.md",
        "id_rsa.pub",
        "cert.crt",
        "server.cer",
        "env.example",
        "config.json",
        "environment.md",
        "env.md",
        "password-policy.md",
    ] {
        assert!(!is_credential_file_name(name), "{name} harus lolos");
    }
}

#[test]
fn credentials_bound_state_tri_state_no_manifest_text() {
    let known = json!({ "credentialsBound": KNOWN_CREDENTIALS_BOUND });
    assert_eq!(credentials_bound_state(Some(&known)), "known");
    for m in [
        json!({}),
        json!({ "credentialsBound": "" }),
        json!({ "credentialsBound": "suntikan <b>teks</b>" }),
        json!({ "credentialsBound": 42 }),
        json!({ "credentialsBound": null }),
    ] {
        assert_eq!(credentials_bound_state(Some(&m)), "unknown_legacy", "{m}");
    }
    assert_eq!(credentials_bound_state(None), "unreadable");
}

#[test]
fn credential_file_name_formal81_grid() {
    for name in [
        "key.asc", "private.asc", "secring.gpg", "private.gpg",
        "service-account.json", "service_account.json",
        "firebase-adminsdk-abc123.json", "google-credentials.json",
        "gcp-key.json", "keystore.json", "dockerconfig.json",
        ".dockerconfigjson", "aws-credentials", ".aws-credentials",
        "azure-credentials", "htpasswd", ".htpasswd", "shadow",
        "passwd", "vault.yaml", "vault.yml", "ssh_config",
        "wallet.dat", "keystore.dat", "private.der",
        "backup.tar.gz", "KEY.ASC", "prod.env", "id_ecdsa",
    ] {
        assert!(is_credential_file_name(name), "{name} harus kredensial");
    }
    for name in [
        "pubring.gpg", "cert.der", "cert.p7b", "settings.json",
        "id_rsa.pub", "env.example", "notes.md", "key.json",
        "monkey.json", "vault.md", "backup.zip", "photos.tar.gz",
    ] {
        assert!(!is_credential_file_name(name), "{name} harus lolos");
    }
}

#[test]
fn credential_file_name_formal82_grid() {
    for name in [
        "random_seed", "gpg.conf", "agent.conf",
        "application_default_credentials.json", "adc.json",
        "keyfile.json", "wallet.json", ".pgpass", ".my.cnf",
        "my.cnf", "redis.conf", ".authinfo", "authinfo",
        "netrc", "seed.txt", "mnemonic.txt", "recovery.txt",
        "keystore-password.txt", "archive.tar", "data.sql",
        "dump.sql", "database.sql", "aws-config", "SEED.TXT",
        "key.asc", "prod.env",
    ] {
        assert!(is_credential_file_name(name), "{name} harus kredensial");
    }
    for name in [
        "pubring.kbx", "pubring.gpg", "config.toml",
        "settings.toml", "notes.md", "schema.sql",
        "photos.tar", "settings.json", "seed.md",
    ] {
        assert!(!is_credential_file_name(name), "{name} harus lolos");
    }
}

#[test]
fn credential_file_name_formal84_grid() {
    for name in [
        "terraform.tfstate", "state.tfstate", "tfstate.backup",
        ".vault-token", "consul-token", "nomad-token",
        "ansible-vault.yml", "vault-pass.txt", "mysql.conf",
        "mongod.conf", "elasticsearch.yml", "kibana.yml",
        "grafana.ini", "prometheus.yml", "pgpass.conf",
        "ssh-agent.conf", ".gnupg.conf", "session.json",
        "cookies.json", "localstorage.json", "history.json",
        "docker-compose.yml", "docker-compose.yaml",
        "docker-compose.override.yml", "compose.yaml",
        "compose.yml", ".gitlab-ci.yml", "jenkinsfile",
        "TERRAFORM.TFSTATE", "seed.txt", "key.asc",
    ] {
        assert!(is_credential_file_name(name), "{name} harus kredensial");
    }
    for name in [
        "pubring.kbx", "pubring.gpg", "config.yml", "notes.md",
        "schema.sql", "settings.json", "compose.md",
    ] {
        assert!(!is_credential_file_name(name), "{name} harus lolos");
    }
}

#[test]
fn credential_file_name_formal85_grid() {
    for name in [
        "kubeconfig.yaml", ".kubeconfig", "terraform.tfvars",
        "vars.tfvars", "backend.hcl", "consul.hcl", "vault.hcl",
        "nomad.hcl", "packer.json", "vagrantfile",
        "sentry.properties", "newrelic.yml", "datadog.yaml",
        "fluent.conf", "logstash.conf", "filebeat.yml",
        "metricbeat.yml", "zabbix_agentd.conf", "nagios.cfg",
        "icinga2.conf", "helm-values.yaml", "values.yaml",
        "VALUES.YAML", "terraform.tfstate", "seed.txt",
    ] {
        assert!(is_credential_file_name(name), "{name} harus kredensial");
    }
    for name in [
        "chart.yaml", "berksfile", "gemfile.lock",
        "podfile.lock", "pubring.kbx", "config.yml", "notes.md",
    ] {
        assert!(!is_credential_file_name(name), "{name} harus lolos");
    }
}

#[test]
fn credential_file_name_formal87_grid() {
    for name in [
        "argocd.yaml", "flux.yaml", "kustomization.yaml",
        "skaffold.yaml", "tiltfile", "earthfile", "dagger.json",
        "serverless.yml", "samconfig.toml", "amplify.yml",
        "netlify.toml", "vercel.json", "firebase.json",
        ".firebaserc", "supabase.toml", "wrangler.toml",
        "fly.toml", "render.yaml", "railway.json", "heroku.yml",
        "app.yaml", "app.yml", "APP.YAML", "values.yaml",
        "terraform.tfvars",
    ] {
        assert!(is_credential_file_name(name), "{name} must be credential");
    }
    for name in [
        "main.tf", "variables.tf", "outputs.tf", "provider.tf",
        "pubring.kbx", "config.yml", "notes.md",
    ] {
        assert!(!is_credential_file_name(name), "{name} must pass");
    }
}

#[test]
fn credential_file_name_formal89_grid() {
    for name in [
        "cloudbuild.yaml", "codebuild.yml", "buildspec.yml",
        "azure-pipelines.yml", "bitbucket-pipelines.yml",
        ".travis.yml", "appveyor.yml", "circle.yml",
        "knexfile.js", "sequelize.json", ".sequelizerc",
        "CLOUDBUILD.YAML", "app.yaml", "serverless.yml",
    ] {
        assert!(is_credential_file_name(name), "{name} must be credential");
    }
    for name in [
        "prisma.schema", "drizzle.config.ts", "package.json",
        "tsconfig.json", "vite.config.ts", "pubring.kbx",
        "config.yml", "notes.md",
    ] {
        assert!(!is_credential_file_name(name), "{name} must pass");
    }
}

#[test]
fn credential_file_name_formal91_grid() {
    for name in [
        ".gitlab-ci.yaml", "drone.yml", ".drone.yml",
        "concourse.yml", "tekton.yaml", "argo-workflows.yaml",
        "spinnaker.yml", "harness.yml", "buildkite.yml",
        ".buildkite.yml", "teamcity.yml", "bamboo.yml",
        "go.cd.yml", "waypoint.hcl", "boundary.hcl",
        "consul-template.hcl", "levant.hcl", "nomad-pack.hcl",
        "pulumi.yaml", "pulumi.dev.yaml", "cdktf.json",
        "serverless.yaml", "sam.yaml", "template.yaml",
        "cloudformation.yaml", "PULUMI.YAML", "cloudbuild.yaml",
        "knexfile.js",
    ] {
        assert!(is_credential_file_name(name), "{name} must be credential");
    }
    for name in [
        "sst.config.ts", "package.json", "pubring.kbx",
        "config.yml", "notes.md",
    ] {
        assert!(!is_credential_file_name(name), "{name} must pass");
    }
}

#[test]
fn credential_file_name_formal92_grid() {
    for name in [
        "ansible.cfg", "ansible.yml", "playbook.yml", "site.yml",
        "inventory.ini", "hosts.ini", "chef.rb", "solo.rb",
        "berksfile.lock", "kitchen.yml", "puppet.conf",
        "hiera.yaml", "salt.yml", "minion.conf", "master.conf",
        "cfengine.cf", "vagrant.yaml", "packer.hcl",
        "packer.pkr.hcl", "terraform.rc", ".terraformrc",
        "terragrunt.hcl", "atmos.yaml", "spacelift.yml",
        "env0.yml", "scalr.yml", "ANSIBLE.CFG", "drone.yml",
        "pulumi.yaml",
    ] {
        assert!(is_credential_file_name(name), "{name} must be credential");
    }
    for name in [
        "package.json", "pubring.kbx", "config.yml", "notes.md",
    ] {
        assert!(!is_credential_file_name(name), "{name} must pass");
    }
}

#[test]
fn credential_file_name_formal94_grid() {
    for name in [
        "group_vars.yml", "host_vars.yml", "vars.yml",
        "defaults.yml", "tasks.yml", "handlers.yml", "roles.yml",
        "requirements.yml", "galaxy.yml", "meta.yml",
        "molecule.yml", "converge.yml", "verify.yml",
        "testinfra.yml", "inspec.yml", "serverspec.yml",
        "goss.yaml", "dgoss.yaml", "vagrantfile.rb",
        "berksfile.rb", "gemfile.rb", "rakefile.rb", "capfile.rb",
        "deploy.rb", "thorfile.rb", "VARS.YML", "ansible.cfg",
        "terragrunt.hcl",
    ] {
        assert!(is_credential_file_name(name), "{name} must be credential");
    }
    for name in [
        "package.json", "pubring.kbx", "config.yml", "notes.md",
    ] {
        assert!(!is_credential_file_name(name), "{name} must pass");
    }
}

#[test]
fn credential_file_name_batch1_grid() {
    for name in [
        "authkey.p8", "key.pgp", "client.ovpn", "vault.kdb",
        "cert.pkcs12", "login.keychain", "login.keychain-db",
        "vault.psafe3", "export.1pif", "store.bks", "key.pvk",
        "sign.snk", "key.pri", "host.rdp", "btc.wallet",
        "phrase.mnemonic", "vault.agilekeychain", "vault.opvault",
        "secret.age", "id_xmss", "id_mldsa44_ed25519",
        "id_mldsa87_p384", "id_ecdsa384_sk", ".s3cfg", ".boto",
        ".curlrc", "gradle.properties", "local.properties",
        "key.properties", "nuget.config", "wp-config.php",
        "logins.json", "key4.db", "cookies.sqlite", ".bash_history",
        ".zsh_history", ".python_history", ".node_repl_history",
        "Login Data", "Cookies", "Web Data", "credentials.tfrc.json",
        "credentials.toml", "accessTokens.json", "azureProfile.json",
        "credentials.db", "access_tokens.db", "identity",
        "database.yml", ".gitconfig", "Capfile", "Fastfile",
        "ansible.yaml", "playbook.yaml", "site.yaml",
        "ssh_host_rsa_key", "ssh_host_ed25519_key", "group_vars.yml",
    ] {
        assert!(is_credential_file_name(name), "{name} must be credential");
    }
    for name in [
        "package.json", "pubring.kbx", "config.yml", "notes.md",
        "id_rsa.pub", "cert.crt", "data.enc", "app.mobileprovision",
        "application.yml", "appsettings.json", "backup.zip",
    ] {
        assert!(!is_credential_file_name(name), "{name} must pass");
    }
}

#[test]
fn credential_file_name_batch2_grid() {
    for name in [
        "auth.json.example", "auth.json.template", ".auth.json.swp",
        "auth.json.swo", "auth.json.tmp", "auth.json.save",
        "auth.json.copy", "auth.json.1", "credentials.zip",
        "auth.zip", "credentials.tar.gz", "token.7z",
        "auth.json.example.swp", "prod-token.json",
        "my-credentials.json", "api-key.json", "auth-token.json",
        "client-secret.yaml", "service-account.toml",
        "access-token.txt", "apikey.json", "api_key.ini",
        "password.json", "private-key.env", "auth.json",
        "secretary.txt",
    ] {
        assert!(is_credential_file_name(name), "{name} must be credential");
    }
    for name in [
        "config.yml.example", "backup.zip", "photos.tar.gz",
        "api-key-rotation.md", "access-token-guide.md",
        "password-policy.md", "monkey.json", "keyboard.json",
        "tokenize.json", "service-accounting.json", "settings.json",
        "notes.md", "package.json", "pubring.kbx",
    ] {
        assert!(!is_credential_file_name(name), "{name} must pass");
    }
}

#[test]
fn credential_path_batch3_grid() {
    use std::ffi::OsStr;
    for rel in [
        ".ssh/id_rsa.pub", ".aws/config", ".kube/config",
        ".gnupg/pubring.kbx", "home/.ssh/known_hosts",
        ".docker/config.json", "gh/hosts.yml",
        ".m2/settings.xml", ".config/gcloud/credentials.db",
        "workspace/auth.json ", "workspace/auth.json.",
        "workspace/prod-token.json",
    ] {
        let name = Path::new(rel).file_name().unwrap();
        assert!(is_credential_path(Path::new(rel), name), "{rel}");
    }
    for rel in [
        "config.json", "config", "hosts.yml", "settings.xml",
        "workspace/config.json", "notes.md", "package.json",
    ] {
        let name = Path::new(rel).file_name().unwrap();
        assert!(!is_credential_path(Path::new(rel), name), "{rel}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let bad = OsStr::from_bytes(b"auth\xff.json");
        assert!(is_credential_path(Path::new("workspace/x"), bad));
    }
}

#[test]
fn credential_path_batch3_alias_cells() {
    for rel in [
        ".docker./config.json", ".docker /config.json",
        ".ssh./known_hosts", ".aws./config",
        "gh./hosts.yml", ".m2./settings.xml",
        ".config./gcloud./x.db", ".kube./config",
        ".gnupg./pubring.kbx",
    ] {
        let name = Path::new(rel).file_name().unwrap();
        assert!(is_credential_path(Path::new(rel), name), "{rel}");
    }
}
