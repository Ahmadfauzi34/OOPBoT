//! Daftar nama persis berkas kredensial policy
//! backup, dipindah verbatim dari policy.rs agar
//! policy tidak tumbuh melewati gate; kandidat
//! formal #84/#85 ditambah di akhir daftar.

pub(super) const CREDENTIAL_FILE_NAMES: &[&str] = &[
    "credentials.json", "credentials", "token.json", "token",
    "oauth.json", "oauth_creds.json", "id_ed25519", "id_rsa",
    "id_ecdsa", "id_dsa", "id_ecdsa_sk", "id_ed25519_sk",
    "passwords.txt", "password.txt", ".netrc", ".npmrc",
    ".pypirc", ".git-credentials", "kubeconfig", "service-account.json",
    "service_account.json", "google-credentials.json", "keystore.json", "dockerconfig.json",
    ".dockerconfigjson", "aws-credentials", ".aws-credentials", "azure-credentials",
    "htpasswd", ".htpasswd", "shadow", "passwd",
    "vault.yaml", "vault.yml", "ssh_config", "wallet.dat",
    "keystore.dat", "private.der", "backup.tar.gz", "random_seed",
    "gpg.conf", "agent.conf", "application_default_credentials.json", "adc.json",
    "keyfile.json", "wallet.json", ".pgpass", ".my.cnf",
    "my.cnf", "redis.conf", ".authinfo", "authinfo",
    "netrc", "seed.txt", "mnemonic.txt", "recovery.txt",
    "keystore-password.txt", "archive.tar", "data.sql", "dump.sql",
    "database.sql", "aws-config", "tfstate.backup", ".vault-token",
    "consul-token", "nomad-token", "ansible-vault.yml", "vault-pass.txt",
    "mysql.conf", "mongod.conf", "elasticsearch.yml", "kibana.yml",
    "grafana.ini", "prometheus.yml", "pgpass.conf", "ssh-agent.conf",
    ".gnupg.conf", "session.json", "cookies.json", "localstorage.json",
    "history.json", "docker-compose.yml", "docker-compose.yaml", "docker-compose.override.yml",
    "compose.yaml", "compose.yml", ".gitlab-ci.yml", "jenkinsfile",
    "kubeconfig.yaml", ".kubeconfig", "terraform.tfvars", "vars.tfvars",
    "backend.hcl", "consul.hcl", "vault.hcl", "nomad.hcl",
    "packer.json", "vagrantfile", "sentry.properties", "newrelic.yml",
    "datadog.yaml", "fluent.conf", "logstash.conf", "filebeat.yml",
    "metricbeat.yml", "zabbix_agentd.conf", "nagios.cfg", "icinga2.conf",
    "helm-values.yaml", "values.yaml",
];
