# Changelog

All notable changes to **OOPBoT** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Fixed
- **Backup create result now states the credential bound instead of only the manifest inside the archive (debt klaim permukaan backup):** a successful backup returned `ok` plus the skip lists with no bound, reading as an absolute key-free claim, while the scoped `credentialsExcluded: "known-credential-files-and-fields"` lived only in the manifest inside the tarball. The create result and the manifest now carry the same two fields from one constant pair in `host/backups/create.rs`: `credentialsExcluded` and `credentialsBound` ("known patterns only; workspace/memori/data copied verbatim, neutral-named secrets not recognized"), so the two surfaces cannot drift apart. Backup behavior is unchanged — known credential files are still excluded at any depth, machine config JSON is still pattern-stripped, and user areas are still copied verbatim; the seam test now pins both directions (auth/`.env` absent and settings stripped, while `workspace/passwords.txt` and a workspace `models.json` key land verbatim exactly as the stated bound says). Remaining stated debt: the HostClient UI does not yet forward the create-result bound to the user, list/info does not yet forward the bound, the restore receipt carries no verbatim bound, and root/`system/` auth/`.env` skips are not named in `skippedCredentials`.
- **Percent-encoded credential names classify by their decoded form (debt persen-decode berulang):** credential-field classification now percent-decodes the name repeatedly (bounded, until stable) before pattern matching, so multi-layer encoded names such as `%2561piKey` and `api%252Dkey` are stripped from staged JSON fields and URL query/fragment parameters instead of passing as neutral. Encoded safe names (`%70rimaryKey`, `%6donkey`) stay safe, malformed percent sequences are left as-is without looping, and kept parameter values are never rewritten. A grid test in `credential_fields.rs` pins 1/2/3-layer encodings, safe encoded names, malformed input, and byte-identical kept values.
- **Plausible secret field names now classify as credentials (formal #68 candidate):** the canonical credential-field pattern in `config/store/credential_fields.rs` also matches `masterKey`, `passcode`, `pin`, `otp`, `myBearer`, `authHeader`/`authorizationHeader`, `cookieValue`, `jwt`, `oauth2`, `secretAnswer`, and `credentialsFile`/`keyFile` paths, and dot separators normalize like `_`/`-` (`api.key` = `apiKey`), so those fields are stripped from staged models/settings and a candidate file holding only one is held instead of passing as neutral. Ambiguous names are decided narrowly (exact + suffix): metadata such as `pinnedVersion`, `jwtExpiry`, `oauth2Enabled`, and `keyFileName` stays safe, as do `primaryKey`/`sortKey`/`monkey`/`keyboard`/`publicKey`/`tokenCount`/`passwordHash`/`apiKeyId`/`secretId`/`clientId`/`keyFingerprint`; a grid test in the same file pins both sides.
- **Env mirror failure receipt names the failed mirror path (debt C3 rollback-menyebut-path):** when syncing the `.env` mirror fails, or rolling the mirror back to its snapshot fails, the returned error now names the mirror file path that failed (never a key value), so the failure receipt is actionable instead of a bare io error. Sync order, snapshot/rollback semantics, and the value gate are unchanged: sync failure still rolls back and leaves auth untouched, pre-commit step failure still restores the snapshot, and post-commit failure still does not roll the mirror back to the old key. A test pins a non-UTF8 mirror failing with its path named, auth unchanged, and the mirror byte-identical.

### Changed
- **Credential-field classification deduplicated onto the canonical store policy (debt dedup credential_field, no behavior change):** the staging hold assessment no longer carries its own copy of the credential field-name pattern; it wraps the canonical `is_credential_field` (exposed by a delegating wrapper in `config/store.rs`, the approved two-file exception) with the one deliberate context difference stated in code — `scannedKeyFingerprint` is not a credential for hold, so a fingerprint-only file is not held as the sole key copy, while strip still removes the fingerprint from models. A 55-name grid test pins hold semantics exactly: safe names (`primaryKey`/`sortKey`/`monkey`/`keyboard`/`note`/`type`/`baseUrl`, fingerprint variants) stay safe and every apiKey/token/password/secret/cookie/session/auth variant stays credential.
- **Backup restore handler seam split into its own module (Fase C penyempitan restore langkah kedua, no behavior change):** the preserve/swap/landing restore handler remainder moved with its body unchanged (visibility, imports, and re-export only) from `host/backups.rs` (247 lines) into `host/backups/restore.rs` (277 lines including its seam test), completing Fase C so `backups.rs` is kernel only (24 lines: module declarations and re-exports) and no backup file exceeds the size hard gate. Host callers keep the same name through a re-export, and a seam characterization test pins restore landing user files and settings while active credentials are preserved back. The preserve/rollback and retention bounds move as-is; no behavior fix rides this PR.
- **Backup restore staging phase seam split into its own module (Fase C penyempitan restore langkah pertama, no behavior change):** the restore staging phase (archive validation, link-free tar extraction, staged credential purge/strip) moved with its body unchanged (early returns wrapped in `Err`, the abort closure as `restore_abort`, the staged result as a struct) from `host/backups.rs` (403 lines) into `host/backups/restore_stage.rs` (283 lines including its seam test), leaving the preserve/swap/landing handler remainder in `backups.rs` (247 lines, out of the Red hard gate; the remainder moves to `restore.rs` in the next Fase C step). Host callers keep the same name, and a seam characterization test pins an old key-bearing archive staging with `auth.json` purged and named, credential fields stripped, user files intact in staging, and the live tree untouched. The link/purge/strip bounds move as-is; no behavior fix rides this PR.
- **Backup stamp/copy-tree seam split into its own module (Fase C seam keempat, no behavior change):** the archive name stamp and config-tree copy (`compact_iso_stamp`, `CopyState`, `copy_config_tree`) moved with bodies unchanged (visibility and imports only) from `host/backups.rs` (514 lines) into `host/backups/copy.rs` (197 lines including its seam test), completing the two-step create split so `create.rs` never grows past the size gate, and leaving only the restore handler in `backups.rs` (403 lines, still over the size hard gate; the 375-line restore handler needs its own narrowing in two steps before it can move). The create handler keeps the same `super::` names through a re-export, and a seam characterization test pins root/`system/` excludes, credential/`conflicts` skips named at any depth, symlink skips named, user files copied, and the compact stamp shape. The exclude/skip bounds move as-is; no behavior fix rides this PR.
- **Backup create handler seam split into its own module (Fase C seam ketiga, no behavior change):** the backup creation handler (`handle_backup_create`: legacy normalization, staging, manifest, copy, staged strip, tar, finalize) moved with its body unchanged (imports and re-export only) from `host/backups.rs` (717 lines) into `host/backups/create.rs` (282 lines including its seam test), leaving stamp/copy-tree and the restore handler in `backups.rs` (514 lines, still over the size hard gate; stamp/copy splits as its own file next so `create.rs` never grows past the gate, restore needs its own narrowing). Host callers keep the same name through a re-export, and a seam characterization test pins the archive excluding `auth.json`/`.env`, stripping staged credential fields, keeping user files, and the scoped `credentialsExcluded` manifest claim. The scoped-claim and external-tar bounds move as-is; no behavior fix rides this PR.
- **Backup policy/path + info/list/delete seam split into its own module (Fase C seam kedua, no behavior change):** the exclude/format constants, credential file-name policy, backups directory and backup-name validation, backup info/list handlers, and the delete handler moved with bodies unchanged (visibility, imports, and re-exports only) from `host/backups.rs` (892 lines) into `host/backups/policy.rs` (234 lines including its seam test), leaving stamp/copy/create and the restore handler in `backups.rs` (717 lines, still over the size hard gate; create/restore seams split in later Fase C PRs). Sibling modules and host callers keep using the same `super::` names through re-exports, and a seam characterization test pins name validation, credential-name variants, and list/delete behavior. The credential-name bounds move as-is; no behavior fix rides this PR.
- **Staged credential guard seam split into its own module (Fase C seam pertama, no behavior change):** the staged-tree credential purge, staged JSON credential strip, and preserve-restore helper (`purge_staged_credentials`, `strip_staged_tree`, `strip_staged_credentials`, `restore_preserved_system`) moved with bodies unchanged (visibility and imports only) from `host/backups.rs` (1,076 lines) into `host/backups/staged_guard.rs` (243 lines including its seam test), leaving policy/path validation, copy/create, info/list/delete, and the restore handler in `backups.rs` (892 lines, still over the size hard gate; create/restore/policy seams split in later Fase C PRs). A seam characterization test pins purge naming `.env`/`auth.json`/archive links and strip removing credential fields and corrupt JSON while user-area files stay verbatim. The strip/purge bounds (formal #60) move as-is; no behavior fix rides this PR.
- **Auth write seam split into its own module (Fase B langkah auth PR2, no behavior change):** saving/removing provider keys, settings defaults, scanned models, and model overrides (`save_auth_key`, `remove_auth_key`, `save_settings_defaults`, `save_scanned_models`, `save_model_override`) moved with bodies unchanged (imports and re-export only) from `config/store.rs` (435 lines) into `config/store/auth_write.rs` (225 lines), completing the C3 two-file auth split (read/purge in `auth_read.rs`, never one final 377-line Red `auth.rs`) and leaving the shared kernel (key fingerprint, corrupt-config quarantine, models/settings writers) plus the CLI user `.env` writer in `store.rs` (231 lines, out of the Red hard gate). The five entry points are re-exported from store so callers are unchanged, and a seam characterization test pins empty-key save as logout and non-object override patch as no-op. No auth semantics change here.
- **Auth read/purge seam split into its own module (Fase B langkah auth PR1, no behavior change):** auth credential extraction, the legacy old-key lookup, and provider-copy purging (`extract_auth_credentials`, `legacy_provider_old_key`, `purge_provider_model_copies`, `purge_provider_root_auth`) moved with bodies unchanged (visibility and re-export only) from `config/store.rs` (597 lines) into `config/store/auth_read.rs` (178 lines), leaving the shared kernel (corrupt-config quarantine, key fingerprint, models/settings writers), auth write (save/remove/scan/override, projected ~215 lines as `auth_write.rs` in the next PR — never one final 377-line Red `auth.rs`, per the C3 correction), and the CLI user `.env` writer in `store.rs` (435 lines, still over the size hard gate). `extract_auth_credentials` is re-exported from store so legacy/config/test callers are unchanged, and a seam characterization test pins token-fallback kinds and remove purging only that provider's models/root copies. No auth semantics change here.
- **Legacy credential migration/cleanup seam split into its own module (Fase B langkah 3, no behavior change):** legacy models-key migration and steady-state credential-copy cleanup (`cleanup_legacy_credential_copies{,_best_effort}`, `legacy_provider_key`, `migrate_legacy_models_keys`) moved with bodies unchanged (visibility, imports, and re-exports only) from `config/store.rs` (889 lines) into `config/store/legacy.rs` (313 lines), leaving the shared kernel (`extract_auth_credentials`, corrupt-config quarantine, key fingerprint), auth read/write, and the CLI user `.env` writer in `store.rs` (597 lines, still over the size hard gate; the auth seam splits as two files next, never one final Red file). The three public entry points are re-exported from store so CLI/host/backup/test callers are unchanged, and a seam characterization test pins cleanup idempotence and the migrate exclude. No migration semantics change here; the BFS bound fix lands separately on the extracted file.
- **Credential-fields policy seam split into its own module (Fase B langkah 2, no behavior change):** the credential-field name policy and URL sanitization (`is_credential_field`, `sanitize_url_string`, `strip_credential_fields`) moved with bodies unchanged (visibility and re-export only) from `config/store.rs` (1,111 lines) into `config/store/credential_fields.rs` (232 lines), leaving legacy migration/cleanup, auth read/write, and the CLI user `.env` writer in `store.rs` (889 lines, still over the size hard gate; legacy/auth seams split in later Fase B PRs, auth as two files). `strip_credential_fields` is re-exported from store so backup/provider/test callers are unchanged, and a seam characterization test pins legitimate neutral-suffix names (`primaryKey`/`sortKey`/`monkey`) surviving the strip. The duplicate `credential_field` definition in `host/backups/staging/hold.rs` is deliberately not unified here: unifying definitions is a potential behavior change in a second file and lands separately if at all.
- **Env mirror seam split into its own module (Fase B seam pertama, no behavior change):** the `.env` mirror (provider variable catalog, mirror paths, snapshot/rollback, and sync) moved with bodies unchanged (visibility and imports only) from `config/store.rs` (1,258 lines) into `config/store/env_mirror.rs` (160 lines), leaving credential policy, legacy migration/cleanup, auth read/write, and the CLI user `.env` writer in `store.rs` (1,111 lines, still over the size hard gate; credential-fields/legacy/auth seams split in later Fase B PRs, auth as two files). A seam test pins the non-UTF8 mirror cell (sync fails, mirror byte-identical, auth unchanged); the HOME-path dedup cell is accepted untested in writing because mutating HOME races parallel tests. The custom-variable logout and rollback-path debts are not fixed here and land in separate PRs on the extracted file (logout also needs the auth seam).
- **Backup tar seam split into its own module (Fase A PR3, no behavior change):** the archive manifest/entry reader, entry-path validation, link-entry detection, and `--exclude` pattern escaping moved with bodies unchanged (visibility, imports, and re-exports only) from `host/backups.rs` (1,291 lines) into `host/backups/tar_guard.rs` (234 lines of production code), leaving backup creation, restore, staging, and credential purging in `backups.rs` (1,076 lines, still over the size hard gate; policy/restore seams split in later Fase A PRs). A characterization test in the new module pins entry validation, exclude escaping, manifest reading, and link detection as they behaved before the move. The known fail-open tar parsing for ambiguous link names (double-space/newline) is moved as-is and fixed in a separate one-file PR after this seam; no behavior fix rides this PR.
- **Staging hold assessment split into its own module (formal #62 seam, no behavior change):** the fixed credential-candidate list, active-counterpart health assessment, and hold-reason decision moved with bodies unchanged (visibility only) from `host/backups/staging.rs` (349 lines, one line under the size hard gate) into `host/backups/staging/hold.rs` (140 lines), leaving the sweep, receipts, and filesystem helpers in `staging.rs` (218 lines). Per-provider health assessment and the remaining formal #62 candidates land in later one-file PRs on top of this seam; no behavior fix rides this PR.
- **Backup staging seam split into its own module (Fase A PR1, no behavior change):** the stale-staging sweep (`sweep_stale_backup_staging{,_older_than}`, owner-pid parsing, process-alive check) and its filesystem helpers (`set_mode`, `remove_any`) moved with bodies unchanged (visibility only) from `host/backups.rs` (1,397 lines) into `host/backups/staging.rs` (120 lines), with the sweep re-exported and the helpers imported back so callers are unchanged; a characterization test covers dead-owner directory entries for the four staging name shapes (`.staging-`, `.partial-`, `.restore-`, `.old-`) in both swept folders, plus non-staging, own-pid, and fresh unparseable-name entries kept. Remaining `backups.rs` seams (tar, policy, restore) split in later Fase A PRs; no debt fix rides this PR.

### Fixed
- **Logout and rotation now clean up custom `.env` mirror variables, not only catalog names (Fase B debt, two extracted files):** a custom provider whose key also lived in the `.env` mirror under a custom variable name (anything outside the provider catalog and `OOPBOT_API_KEY`) kept that copy alive through rotation and logout, because sync only knew catalog names. Saving a key now scans the mirror files for custom variables holding the old or new key and records their names (names only, no secret) as `envMirrorVars` in the provider's `auth.json` entry, kept across rotation; sync then treats a recorded variable like `OOPBOT_API_KEY`: rotation updates it and logout removes it only while its value is still the old key, so a value the user replaced is never touched, and catalog/`OOPBOT_API_KEY` behavior is unchanged. Logout also scans the mirror for the old key and merges what it finds with the record, so a custom variable added after the last save — or an old auth entry without the record — is still removed on logout instead of leaving the key alive (formal #65 candidate), under the same value-equals-old-key gate. Honest bound: another variable that coincidentally holds the same key value is recorded as a mirror of this key; the value-equals-old-key gate is what guards its update/removal. Inline comments (`CUSTOM_KEY=<key> # note`) are parsed as comments in the shared scan/sync line parser — a `#` inside a quoted value or glued to the value is not a comment — so a custom variable with an inline comment is recorded and removed on logout instead of leaving the key alive; sync rewrites preserve the user's inline comment (catalog variables included).
- **Restore refuses ambiguous link/config names instead of extracting them (Fase A PR4, C2 Pilihan B):** link detection parsed `tar -tvzf` by splitting on whitespace and rejoining with single spaces, so a symlink named with a double space, a newline/tab/non-UTF8 byte (shown escaped by GNU tar), a leading/trailing space, a backslash, or ` -> ` produced an `--exclude` pattern that missed the entry and the link extracted into staging, where a directory symlink becomes a write path out of staging for later entries. Detection now cross-checks the raw `tar -tzf` names (no trim) against the `tar -tvzf` entry lines by count, finds each link name as an exact suffix match of a raw name (not by field position, so the device tar variant's verbose grammar is not locked), and refuses ambiguous names on link entries and in the machine `config/` area before extraction, with the escaped name and the manual recovery path (extract outside the app, import what is needed) in the error. Legitimate double-space names in `config/workspace/`/`config/memori/` non-link files still restore, and a clean single-space link is still excluded (a symlink excludes only its own name, so a legitimate target file still restores; a hardlink excludes both of its names as before, since the regular first name carries the same inode content, so a legitimate file that was hardlinked is dropped and that is stated); a legitimate backslash in a link name is refused and that is stated. Honest bounds: a newline in a workspace name is still refused by the global line count on tar variants without quoting, the three tar invocations do not bind the inspected bytes to the extracted bytes, and the device (toybox/busybox) verbose format has no device falsifier yet — the suffix match is the mitigation, not proof.
- **Held staging is visible outside the capped guard log, and sweep delete failures leave a receipt (formal #62):** a held `.old-`/`.restore-` entry was announced only by a `guard: staging ditahan …` line in `data/log/guard.log`, which dedups consecutive repeats and keeps only its last 100 lines, so retained plaintext could go silent once other guard lines pushed the receipt out; a failed sweep deletion was silent apart from not being counted. Every sweep now rewrites `data/log/staging-hold.txt` atomically with one `sebab=… path=<exact path>` line per held entry (the file is removed when nothing is held, and a failure to write the surface itself leaves a `guard: staging permukaan-retensi-gagal …` receipt, and an enumeration failure (unreadable swept folder, other than not-found) preserves the previous surface with a `sebab=enumerasi` receipt instead of deleting it as if nothing were held), and a deletion failure leaves `guard: staging gagal-hapus path=… error=…`. Honest bound: the surface is rewritten per sweep, so it can be stale between sweeps or after a manual deletion until the next sweep runs. Re-audit follow-ups: a staging owner pid reused by a non-oopbot process (readable `/proc/<pid>/cmdline` without `oopbot`, or a zombie's empty cmdline) no longer retains plaintext forever, and a 24-hour age cap (embedded `.restore-`/`.old-` timestamp, else mtime) sweeps even a live owner's staging — a held sole-credential entry still holds past the cap; the hold surface now has a reader, riding the backups list as `stagingHold` and shown on the Backups screen; and partial-failure receipts are complete — a delete failure states `sisa=ada|hilang`, a surface-write failure states its `error=…` and cleans its temp file, and the surface lands 0o600.
- **Staging hold health is now per-provider across all six paths, corrupt candidates hold, and fake-healthy active files do not free (formal #62):** a healthy active counterpart used to free a held `.old-`/`.restore-` entry by path alone, so an active file carrying only provider B swept the entry holding the only copy of provider A, and the candidate's contents were never judged, so an empty candidate was retained forever beside an unhealthy active file. The hold assessment (`host/backups/staging/hold.rs`) now unions the providers the candidate carries across `system/auth.json`, `auth.json`, `system/.env`, `.env`, `system/models.json`, and `models.json`, and frees the entry only when the active union across the same six paths covers every one of them (auth/models provider ids, `.env` variable names; a credential with no provider wrapper needs the same unwrapped form active). Candidates are judged broadly (the strip/migration name pattern, so `myToken`/`clientSecret` hold), while active files are judged strictly by the forms the real readers use: an `auth:"oauth"` string, refresh-only or `scannedApiKey`-only auth entry, wrapper-less models, placeholder values, a `.env` variable whose first occurrence is empty (dotenvy first-wins), a top-level models credential beside `providers` without the same unwrapped form active, and a symlinked active file (including one pointing at the candidate itself) are fake-healthy and free nothing. An empty or credential-free candidate no longer holds; a corrupt candidate now holds with `kandidat-korup` because its contents are not proven key-free, a symlinked candidate holds without being followed, and a corrupt active counterpart holds with `padanan-aktif-korup` only while some candidate provider is still uncovered by the other active paths. Honest bounds: the six-path candidate list is fixed, so a credential outside those paths still sweeps, and a provider deliberately removed from the active files (logout) or a corrupt candidate still present in the entry keeps it held until handled manually.
- **Stale-staging sweep no longer deletes the only copy of active credentials (Major 1, hold+receipt):** a dead-owner `<config>.old-…` directory (the whole previous config renamed aside during restore) or `<config>.restore-…` staging (a pre-credential-stage-1 backup being restored is not stripped) used to be swept without looking inside, so a crash mid-restore could leave it holding the only `system/auth.json` and the next sweep deleted it silently apart from a count. The sweep now checks a fixed candidate list inside those two shapes — `system/auth.json`, `auth.json`, `system/.env`, `.env`, `system/models.json`, `models.json` (legacy model keys live in both models locations), no recursive walk — and sweeps only when the same-path active counterpart is healthy: readable and carrying a real credential (a corrupt, empty, provider-less, or scan-fingerprint-only active file does not count; a corrupt active file holds with reason `padanan-aktif-korup`). Otherwise the entry is held in place, with no forced-age deletion, and every sweep that holds it again leaves a `guard: staging ditahan sebab=… path=<exact path>` receipt in `data/log/guard.log`; the swept count never includes held entries. `.staging-`/`.partial-` entries made by the current process sweep as before. Honest bound: the candidate list is fixed, so a credential stored only outside those paths (for example a custom settings file) is still swept with the entry. Re-audit then closed three shapes: a commented-out `.env` line (or an empty value with an inline comment) no longer counts as a healthy active credential, the reader's own `auth.*`/`authorization`/`oauth`/`refresh` forms now count as healthy so a held entry is not retained forever beside a healthy counterpart (type-only/note-only/scan-fingerprint still hold), and a plain-file `.old-…` entry sweeps instead of being held forever on ENOTDIR.
- **Credentials stage 1 (external audit): backups carry no keys, one 0o600 source, corrupt config quarantined:** a config backup used to be a plaintext tar.gz holding `system/auth.json`, `system/.env`, and a `models.json` that duplicated every provider key (`apiKey`/`scannedApiKey`, written with default permissions beside the 0o600 `auth.json`). Backups now exclude `auth.json`/`.env` at the legacy root and in `system/`, strip credential fields from the staged models/settings copies, declare `credentialsExcluded` in the manifest, and land 0o600; restoring an old key-bearing backup skips its credential entries (named in the result as `credentialsSkipped`), strips its staged models/settings, and preserves the keys currently in use instead of deleting or replacing them — keys are re-entered manually after a restore. `auth.json` is the single source for provider keys: provider/custom/local saves no longer write `apiKey` into `models.json`, scan state stores a non-reversible key fingerprint instead of `scannedApiKey`, legacy duplicate keys are migrated into `auth.json` with a guard receipt before being stripped on the next models write (read fallback only until then; a provider entry being saved/removed is not resurrected), staged models/settings that are corrupt (invalid, non-object, or non-UTF-8) are excluded from the backup and named in the result (`corruptConfigExcluded`/`corruptConfigSkipped`) instead of being archived or landed as-is, and the stripped field list covers the credential names the auth reader itself recognizes (`token`, `accessToken`, and friends), and models/settings writes are 0o600. A corrupt (invalid, non-object, or non-UTF-8) auth/models/settings file is no longer silently overwritten from `{}`: before a write it is quarantined byte-identical under `conflicts/<name>.corrupt-<stamp>` at 0o600 with a `guard: config korup …` receipt, so other providers' keys in the damaged file stay recoverable. Formal #59 and the follow-up external audit then closed the remaining copies: credential stripping is pattern-based (normalized names and `apiKey`/`token`/`secret`/`password`/`credential` suffixes, so web-search keys and `api_key`/`bearer`/`credentials` are stripped, and URL userinfo/sensitive query parameters are removed), backups exclude `auth.json`/`.env`/`conflicts/` and known credential files (`credentials.json`, `token.json`, private-key names) at any depth, strip every staged config JSON outside the user areas, and skip symlinks/hardlinks (named as `skippedLinks`/`skippedCredentials`); restore never extracts symlink/hardlink entries and purges staged credential entries and `conflicts/` before anything lands, and any strip/quarantine/chmod/preserve/cleanup failure stops honestly instead of reporting success. `auth.json` wins over legacy `models.json` keys everywhere, logout/empty-save/rotation purge legacy copies and sync the `.env` mirror, a corrupt `system/` copy quarantines the stale root copy with it, legacy keys in every reader-recognized form migrate without overwriting OAuth refresh-only entries, scan fingerprints (SHA-256) live only in `auth.json`, stale backup/restore staging is swept after an hour, and restore migrates a legacy-only live key into `auth.json` instead of deleting it. Re-audit then closed the common shapes still leaking: URL fragments (`#access_token=…`) are sanitized like query parameters, plural/`passwd`/`pwd`/`cookie`/`session` field names strip, backups also exclude `.env.*`, `secret*`, and `*.bak` files, an auth entry with no actual credential (type-only/note-only) no longer blocks legacy migration and loses the key, and logout/rotation purge quarantines a corrupt models/auth copy before touching it instead of overwriting it from `{}`. A further re-audit closed the next layer of common shapes: `cookies`/`sessionId`/`userPwd` fields, semicolon-separated fragment parameters (`#state=ok;access_token=…`), and credential files named `.envrc`, `credentials.*`/`token.*` in any format, or editor copies (`*.old`/`*.orig`/`*~`) no longer enter a backup (and are skipped on restore), and a nested wrapper entry without a real credential inside (`{"auth":{"type":"oauth"}}`, `{"credentials":{"note":"hi"}}`) no longer blocks legacy migration and loses the key — wrapper values are judged recursively, so a real refresh/key inside a wrapper still wins. Honest bound: a secret stored under a neutral field name (for example `note`) in a config JSON is not recognized as a credential. Formal #60 and the external Major findings then narrowed the claim to its evidence: stripping gained an explicit suffix list (`secretKey`, `accessKeyId`/`aws_secret_access_key`, `encryptionKey`, `signingKey`, `sessionKey`, `passphrase` — not a generic `*key`, so `monkey`/`keyboard` survive) plus scheme-relative URLs and percent-encoded parameter names; the manifest now declares `credentialsExcluded: "known-credential-files-and-fields"` instead of an absolute boolean, plain `credentials`/`token`/`oauth.json` files are excluded, and known non-JSON config files (toml/yaml/yml/ini/conf) in the machine area are excluded and named (`nonJsonConfigExcluded`/`nonJsonConfigSkipped`) instead of copied verbatim; strip-only legacy forms (`api_key`, `bearer`, `credentials` wrappers) migrate into `auth.json` before stripping instead of vanishing, with a receipt when auth wins and the legacy copy is dropped; stale staging is swept by owner pid (dead owner swept immediately, live owner kept at any age); restore link detection is fail-closed (a failed tar listing stops the restore instead of extracting blind, and exclude patterns are glob-escaped); the `.env` mirror is synced transactionally before the authoritative auth write with snapshot rollback, so a sync failure leaves the old key authoritative instead of stranding it in `.env` after rotation/logout; and steady-state cleanup now cleans the legacy root `models.json` too, not only the authoritative copy. Re-audit delta5 then closed the last three: legacy migration now judges the same pattern stripping does (explicit suffixes like `mySecretKey`/`myPassphrase`/`accessKey`, credential arrays, and deep nesting migrate into `auth.json` instead of being stripped into oblivion), non-JSON config formats beyond the first five (`properties`/`cfg`/`xml`, and any non-JSON file inside `system/` except `.md`, including `notes.txt`) are excluded from backups and named instead of copied verbatim, and a purge failure after the auth write no longer rolls the `.env` mirror back to the old key while `auth.json` holds the new one (model-copy purge runs before the auth write, root-auth purge after, and the mirror rolls back only while auth is unwritten).
- **Four Medium findings from the curated #170–#172 external review are closed:** closing the PTY terminal now sends SIGHUP to the process group first — an interactive shell ignores SIGTERM, so every close used to pay the full 500 ms grace before SIGKILL; the same grace is now a real cleanup window and a normal close finishes well before it. `run_shell` no longer hangs on a background child holding the output pipe after the leader exits (`sleep 100 & echo hi`): the group guard stays alive during a bounded 2-second pipe join (stop during that window kills the group), then the group is stopped with a `guard: pipe … sebab=pipa-tidak-tutup` receipt in the result and `data/log/guard.log`; unbounded background work belongs in `background_start`. A tool result object whose JSON serialization crosses the 100,000-byte context cap only through escaping (a whole `read_file` content under its own field cap) now shrinks its longest string field head+tail with a byte label — structure and other fields intact, `truncated` flipped honestly, guard receipt riding in the result — instead of being wrapped as marked text with its middle dropped; the wrapper remains only for bulk no string field can absorb. Provider retry classification no longer reads a custom baseUrl's port as an HTTP status (`http://localhost:400/…` was NonRetryable "request", `:401` auth, `:503` provider-transient): digits after `:`/`/` are ignored, an unknown status falls through to the message checks, and a localhost network error retries as `network` whatever the port. Formal #58 follow-ups: digits after `=`/`?`/`&` (URL query, `?api=401`) are likewise not a status; a shrunk object gains an honest `truncated: true` even when the field was absent, and up to 16 medium fields shrink per pass so many-field results keep their structure instead of exhausting shrink fuel into the wrapper; the pipe-join drain shares one 200 ms deadline across readers (bound is grace + 200 ms, not per reader) and its receipt names the pid — or states `pid=none-grup-tidak-dibunuh` when the leader was already reaped and no group was killed.

## [0.5.49] - 2026-12-29

### Fixed
- **Thinking levels are now strict per Google model, from one table shared by the catalog and the wire:** Gemini 3/4 models send `thinkingLevel` at exactly the levels Google's thinking guide lists for that model (Flash/Flash-Lite minimal–high, 3.1 Pro and 3.7/3.8 Flash low–high, 3 Pro low/high) and no longer offer Off, which those models cannot do — a stored Off clamps to the model's lowest level instead of sending the rejected `thinkingBudget: 0`. Gemini 2.5 keeps `thinkingBudget` inside each variant's range (Flash/Flash-Lite can still turn off, Pro cannot). Gemma, unknown Google models, and image/live/tts variants outside the one exact table entry (`gemini-3.1-flash-lite-image`, minimal/high) are sent no `thinkingConfig` at all and offer only Off — their levels are never guessed from a flash/pro substring. A user `thinkingLevelMap` can still narrow the offered levels but cannot widen them past the model's table, and `reasoning: false` metadata no longer offers Off for a Gemini 3 model either — it still passes the strict intersect and the wire sends that clamped level's `thinkingConfig` (minimal) instead of none, so the server default cannot think above the catalog intersect. Every clamp that changes the requested level now leaves a `guard: thinking … sebab=clamp` receipt in `data/log/guard.log` at the catalog clamp point the normal startup/sync/set path passes through — a stored Off becoming the model's lowest paid level, `xhigh`→`high`, `high`→Off on Gemma, and the `reasoning: false` cell included — instead of rising silently (consecutive identical lines dedup), and an unknown level string leaves a `sebab=level-tak-dikenal` receipt in every cell (catalog clamp falls to the lowest level; the wire rejects it with no `thinkingConfig`) instead of being silently mapped to Off/medium.
- **An activated skill now declares itself active instead of leaving the model to re-judge its catalog description after compaction:** the v0.5.48 device falsifier showed the body was in fact attached (the dedup receipt only leaves when the refresh finds the skill and re-attaches heading+body; a missing/unloadable/over-cap skill is revoked with a `skill hilang` receipt instead), but the attachment was a bare `## Skill aktif: <name>` heading plus body under a catalog whose description said "only when the exact phrase" — after compaction erased the conversational evidence of activation, the model re-evaluated that description as a per-turn gate and ignored the attached body, while dedup correctly refused re-activation, leaving no recovery. The attachment and the `activate_skill` payload now carry one shared declaration that the skill is already active in this session, its description trigger was satisfied at activation and is not re-evaluated per turn, and its body stays in force including after compaction until the session changes; the catalog states the same rule (description is the activation trigger, not a per-turn gate), and a bare `/<skill>` prompt now says the skill is active and its body is to be followed. No new brake: dedup, caps (the declaration counts inside the existing attachment/payload caps), and receipts are unchanged.

## [0.5.48] - 2026-12-28

### Fixed
- **Invalid skills and compaction-dropped skill bodies are no longer silent:** an invalid skill now leaves one `guard: skill invalid nama=… sebab=…` receipt per session on the timeline and in `data/log/guard.log` (reported again if it is fixed and breaks again), instead of only a catalog line in the system instruction the user never sees. Reloading the same session after compaction no longer clears activated skills, so the body stays attached; and a skill whose body cannot be attached (missing, unloadable, or over the 32,000-byte total attachment cap) is revoked from the dedup set with a reasoned `guard: skill hilang …` receipt, so it can be activated again instead of being answered already-active over a body that is not there. A queued missing-skill receipt also survives switching sessions before the next turn displays it, instead of being dropped to a log-only line. Invalid-skill identity is the raw label+reason (with a fingerprint in the receipt line), so two invalid skills whose cleaned display collides (`a b` vs `a-b`, or differing only past the display cap) are both reported instead of merging silently; and re-activating a skill that turned invalid returns its missing receipt, not the pending invalid line for the same name.

## [0.5.47] - 2026-12-28

### Added
- **Standard skills, stage 2 (model activation):** the persistent RPC surface registers an `activate_skill` tool whose `name` parameter is an enum of the session catalog (no catalog, no tool; a name outside the catalog cannot be called). Activation returns the full SKILL.md body wrapped in a name/source/root marker, with `compatibility` and `allowed-tools` stated as author declarations (not permission, not a guarantee), a name-only resource list, and a byte-labelled head+tail truncation with a pointer to the whole file for oversize bodies. Activation is deduped per session across the tool, slash, and prompt-match paths — a second activation returns an already-active marker instead of injecting the body again — and leaves one `guard: skill aktif … cara=tool` receipt line (dedup leaves its own reasoned line) in `data/log/guard.log` and the tool result. The whole activation payload (marker, declarations, resource list, body, truncation label) is capped at 16,000 bytes, and a body over the 256 KiB read bound is still labelled with its true byte size and shown with its real head and tail. An activated skill that disappears from the catalog or stops loading is revoked from the dedup set with a `guard: skill hilang …` receipt instead of being silently dropped while dedup still claims it active. A non-UTF-8 body is budgeted on its lossy text (each invalid byte expands to a 3-byte replacement character) while the truncation label still counts the raw bytes actually shown, so a huge binary body cannot break the payload cap. An activated skill also lives in the system instruction, outside history, so history compaction cannot drop it. `compatibility` over 500 characters is invalid like other spec bounds. The dedup set is cleared on session switch/fork/clone/new so an activated skill never leaks into the next session, slash/prompt-match dedup leaves the same `guard: skill dedup …` receipt as the tool path, and the total activated-skill attachment in the system instruction is capped at 32,000 bytes with an omitted marker naming skills that did not fit.
- **Standard skills, stage 1 (discovery + progressive disclosure):** the persistent RPC surface discovers skills from `~/.oopbot/skills/<name>/SKILL.md` and `<workspace>/.agents/skills/<name>/SKILL.md` (workspace wins a name clash, the shadowed one is declared). The initial context carries only each valid skill's name+description under a labelled cap; a skill's full SKILL.md loads only when the prompt matches its description (keyword heuristic, stated as such) or the user calls `/<skill-name>`, and each activation leaves a `guard: skill aktif …` receipt line shown on the timeline. `allowed-tools` is a declaration, not permission — existing tool confirmation cards apply unchanged. Multiline plain, single-quoted, and double-quoted descriptions are folded from their indented continuation lines instead of being silently truncated at the first line. Invalid skills (broken frontmatter including unclosed quoted scalars, name/folder mismatch, empty or oversize description, builtin-slash clash, symlinked skill) are declared invalid in the catalog and never activated silently. CLI lean does not load skills.

## [0.5.46] - 2026-12-28

### Fixed
- **Web fetch no longer lands on the local network, and POST uses the existing approval card:** `fetch_page` now refuses before connecting when the URL is not http/https, carries credentials, names a private/loopback/link-local/mapped-IPv6 or non-canonical numeric address (`2130706433`, `0x7f000001`), a `.local`/bare hostname, or a hostname whose DNS answers include any non-public address; the connection is pinned to the validated IP with the original Host/SNI, redirects are followed manually (at most 5) and re-validated per hop with https-to-http downgrades refused, and a denied hop leaves a `guard: ssrf …` receipt line. The result names `final_url` and the redirect hops. `fetch_page` also accepts `method: "POST"` with a body, gated by the same confirmation card as other outward actions, and the card shows the content type and the body it would send (long bodies truncated with a byte label) instead of a blind URL; any redirect that would carry that approved body to a different origin (scheme, host, or port) stops honestly instead of forwarding it without a new card. GET stays ungated. Search-engine endpoints from user configuration are unchanged.
- **Guard events leave one deduped receipt line:** timeout, context truncation, exhausted provider retry, and tool-pair sanitization now each record one reasoned line in a single shape (`guard: timeout tool=… batas=…s`, `guard: truncate tool=… A/B byte`, `guard: retry habis kelas=… percobaan=…`, `guard: sanitize buang=N sebab=…`) in `data/log/guard.log`, consecutive identical lines deduped and the log trimmed to its last 100 lines, with the same line shown on the timeline surface that already reported the event. Receipt lines never carry raw tool output. No new brake: nothing is capped, detected, or forced to answer — the events only stop being silent.
- **Tool-call pairs are sanitized once for every wire:** before dispatch to OpenAI-compatible, Responses, Anthropic, or Gemini, the request copy drops unanswered calls, orphan answers, undeclared tools, and duplicate call ids, reorders answers to follow call order, and drops empty turns — each drop leaves an honest `[sanitasi: …]` marker instead of vanishing silently. Stored history is never touched.
- **Provider retry is classified at one point:** 401/403 credentials, malformed 400, and exhausted credit now fail immediately with an honest error instead of paying retry delays that cannot succeed, while 429/503 and network drops retry a bounded number of times with backoff that honors the provider's `Retry-After` header (capped, still abortable). Retry events and the final error name their class (`auth`, `credit`, `rate-limit`, `provider-transient`, `network`) and attempt count; an exhausted retry ends as an honest unfinished turn the user can continue, never a forced answer from partial results.
- **Timeout and stop kill the whole process group on every spawn path:** one shared helper (`common::process_group`) now terminates shell, background, ACP agent/terminal, engine login, aria2 download, bounded git, and PTY children the same way — SIGTERM to the process group, a short grace, then SIGKILL to the group — instead of some paths killing only the leader and leaving grandchildren orphaned. Cancelling `run_shell` mid-run also kills its group, and the ACP agent now spawns in its own process group so shutdown reaches its descendants.

## [0.5.45] - 2026-12-27

### Fixed
- **Standard receipt log stays bounded and every refusal is recorded:** an `AGENTS.md` carrying the standard's `## A. Memori` heading without a version marker — the one touch that used to stay silent — now leaves a `refuse heading-without-marker` receipt instead of looking like success. Repeated refusals for the same reason no longer add a line each host start, `data/log/agents-standard.log` is trimmed to its last 100 lines, and stale atomic-write temp files (`.AGENTS.md.tmp-*` older than ten minutes, left by a crash) are swept on host start while a fresh temp another host may still be writing is left alone.
- **An archived chat from before the `system/` move opens and stays out of the inbox:** archive marks are canonicalized at the one read point in `Preferences`, whichever store they came from, so the archived chat and subagent screens (which test the current `~/.oopbot/system/sessions/…` spelling against the marks) no longer bounce a pre-`system/` transcript straight back, and the chat inbox receives canonical keys, so a legacy-archived chat's entry is really dropped and its stopped run stays out. The legacy JSON migration collapses the two spellings of a session into one canonical row (earliest archived time, latest touched time) instead of two rows, and touching a chat writes only the canonical key, collapsing a pre-`system/` row into it while keeping its archive mark.

### Changed
- **Behavior standard v3: honest index dates, exact paths, index distillation:** the seeded standard now requires memory dates from the device clock (`date +%F`, never guessed), writes every path in one exact form (no joining slash-terminated folders, closing the `memori//INDEX.md` double slash seen on device), names `~/.oopbot/MEMORY.md`/`USER.md`/`IDENTITY.md` explicitly, and distils a topic index past 200 lines by moving finished projects one line each to `~/.oopbot/memori/topik/arsip-YYYY.md`. Homes carrying the v1 or v2 block upgrade in place through the existing atomic write + receipt path (`upgrade v2->v3`); user edits outside the block stay verbatim and the 4,000-character context cap still refuses oversize results.

## [0.5.44] - 2026-12-27

### Fixed
- **Behavior standard paths are explicit (`~/.oopbot/…`), and v1 homes upgrade in place:** the standard spoke in home-relative paths (`memori/topik/INDEX.md`, `workspace/<project>/`) while the agent's cwd is `~/.oopbot/workspace`, so on device `ls memori` failed and projects nested into `workspace/workspace/`. The seeded standard (marker v2) now names every path from the home root and forbids the nesting; a home already carrying the v1 block has that block replaced in place by v2 — user edits outside the block stay verbatim, a second start changes nothing, and a result that would cross the 4,000-character home-context cap is not written. The append/upgrade write is atomic (temp file + rename in the same folder), so a crash mid-write never truncates user edits outside the block, and every host start that touches the standard leaves one reasoned receipt line (`append v2`, `upgrade v1->v2`, or `refuse <reason>`) in `data/log/agents-standard.log` — a silent refusal is no longer indistinguishable from success.

- **A chat archived before the `system/` move can really be restored or deleted now:** archive marks are written and removed under the canonical `~/.oopbot/system/sessions/…` spelling, the same spelling reads canonicalize to, instead of the exact spelling the caller happened to pass. A mark still keyed by the pre-`system/` spelling no longer survives restore/delete by the current spelling (and a new chat at the same path no longer starts archived), and archiving over such a mark collapses it into the one canonical key keeping its earliest time instead of leaving two keys whose read order decided the archived time.

## [0.5.43] - 2026-12-27

### Added
- **Existing homes receive the behavior standard too:** on host start, an `AGENTS.md` seeded before the A-D standard gets the marked standard block appended once — user edits stay untouched above it, a second start changes nothing, and an `AGENTS.md` already so large that the block would fall outside the 4,000-character home-context cap is left alone rather than carrying a standard the agent never reads (trim it and the next start installs the block). Symlinked or non-regular `AGENTS.md` is not followed.
- **Behavior standard in the seeded home `AGENTS.md`:** a fresh home now seeds the agent's working standard, not just three lines — when to read/write memory (index first, durable facts written the same session with date + source, secrets and unproven speculation never), projects born as `workspace/<project>/` folders before their first file instead of littering the workspace root, every project folder recorded the same session as one line in `memori/topik/INDEX.md` (scratch and one-off files not recorded), and the bounds of memory proactivity (record binding decisions and proven facts unprompted; identity/profile changes, memory deletion, and inferred traits ask first), plus the structured debug loop (repro, evidence from the enforcer, falsifiable hypothesis, falsifier with negative control, written report). The seed stays within the 4,000-character home-context cap, pinned by a test; existing homes are untouched (create-if-absent as before) — bringing the standard to an already-seeded home is a later stage.

## [0.5.42] - 2026-12-26

### Fixed
- **The remaining no-model surfaces are neutral too:** the model sheet no longer lists the catalog's Google models before any provider is connected — the engine offers only models of providers carrying credentials, and an empty sheet says to connect a provider in Settings. Attaching photos without a model reads **No model connected** instead of claiming a text-only model (pasting an image says the same), and a provider failure that comes back without a reason now says so and names the broad possible causes — helper not running or connection dropped, credentials empty or rejected, network unreachable — instead of a bare "The Termux helper failed."


## [0.5.41] - 2026-12-26
### Fixed
- **No model is claimed before one is connected:** a fresh install showed "Gemini 3.5 Flash Lite" in the model chip before any API key was entered, because the catalog default leaked onto the surface. Until a provider carries credentials the engine now reports no model and the chip reads **No model connected**; the reference catalog plants no default provider/model, and the FFI engine constructor requires the caller to name its model instead of silently defaulting to Gemini. Once a provider is connected, the chosen/default model shows exactly as before.

## [0.5.40] - 2026-12-26

### Changed
- **APK back to arm64-only:** the universal APK of 0.5.39 carried a second `liboopbot.so` (x86_64) with no real need, so `abiFilters` and `jniLibs` are `arm64-v8a` only again, the APK name returns to `oopbot-<tag>-arm64.apk`, and releases no longer publish `liboopbot-x86_64-linux-android.so`. What x86_64 actually needs stays: the `oopbot-x86_64-linux-android` engine binary, setup's `uname -m` asset selection, and the one architecture table — an x86_64 emulator (Instabox debug) runs the arm64 APK by translation against the native x86_64 Termux engine, which is where the cross-architecture work matters.

## [0.5.39] - 2026-12-25

### Added
- **x86_64 Android support:** the engine now also builds for `x86_64-linux-android` (emulators and x86_64 devices, where the arm64 engine was refused by the Termux linker), and the APK is universal (`arm64-v8a` + `x86_64`, renamed from `oopbot-<tag>-arm64.apk` to `oopbot-<tag>.apk`). Architecture is one table (`common::arch` in the engine, mirrored in the app) instead of scattered assumptions — the same table a future Linux host server row joins. Setup picks the engine asset from Termux's own `uname -m` (never the app's ABI, which translation can make differ), an unknown architecture refuses honestly before any download, and a downloaded engine whose ELF machine bytes do not match the device is refused before it runs. The aarch64 asset name and the arm64 setup path are unchanged.

## [0.5.38] - 2026-12-25

### Changed
- **Machine entries move into `~/.oopbot/system/`:** the home root now holds only your furniture (`workspace/`, `memori/`, `data/`, the root `.md` files); auth, settings, models, sessions, engines, extensions, `bin/`, `tmp/`, logs, and the ACP schedule socket live in one machine folder. On host/CLI/RPC start a locked, idempotent migration renames the old root entries into `system/` (byte-identical, `auth.json` last and only after a write probe proves the folder writable — if the probe fails nothing moves and login keeps reading the old location). Reads fall back to the old root only while no `system/` copy exists; writes always land in `system/`. If both copies exist, `system/` is authoritative and the root copy is quarantined untouched under `system/conflicts/` (directories merge per file, same-name root files quarantine with their relative path) — nothing is deleted automatically, and a quarantined `auth.json` is still a credential. `extensions/` and `bin/` are closed in full, with no exception: the Explorer no longer shows them and the agent cannot read or write them (editing an extension now means Termux outside the app, until a dedicated approval-gated editor exists). Stored session paths from before the move are translated on read, so old chats, schedule ownership, archive marks, drafts, and caches keep meeting. Backups keep excluding sessions/`bin/`/`tmp/`/logs (now under `system/`, plus `conflicts/` and the migration lock), and restoring never deletes the live sessions. **Downgrade note:** an older version reads the root and would find it empty after migration — to go back manually, move the contents of `~/.oopbot/system/` back into `~/.oopbot/` (in Termux, with the app stopped) before running the old version.
- **Machine JSON hidden from the agent and the Explorer:** `~/.oopbot` doubles as the engine config dir, so `auth.json`, `settings.json`, `models.json`, `sessions/`, `engines/` and friends used to sit visible in the pinned workspace's Explorer and readable/editable by the agent's file tools. They are now machine-owned by one shared list: the Explorer never lists or searches them and refuses every file operation on them (whichever root spelling reaches them), the agent's `read_file`/`write_file`/`edit_file`/`list_dir` refuse them outright — the `auth.json` secret never enters the context — and a shell command naming `.oopbot`/`OOPBOT_CONFIG_DIR` at all requires your confirmation unless every mention is an exact user-owned path (`workspace/`, `memori/`, a root `.md`, `data/README.md`) with no machine entry name and no expansion that could rewrite the spelling (ANSI-C `$'…'`, brace `{a,b}`, parameter `${x:-…}`, glob — even split up or quoted, like `cd ~/.oopbot && cat auth.json` or `~/.oopbot/'auth'.json`) — a path built without spelling either cannot be caught by mention scanning, and the guard also follows a custom `OOPBOT_CONFIG_DIR`. User-owned home files (`workspace/`, `memori/`, the root `.md` files) stay open, and the app's own settings/session surfaces keep full access. `data/results/` and `data/log/` are closed to the agent's direct file/shell access (receipts are read back only through the chat-scoped, capped `recall_get`) while staying visible to you in the Explorer.

### Added
- **Large tool results become receipts (`~/.oopbot/data/results/`):** a tool result over 4 KB no longer floods the persistent agent's context or gets truncated into oblivion — the full result is stored as an addressed blob in the OOPBoT home and the context receives a compact deterministic receipt (id, tool, size, summary, head/tail). The new `recall_get` tool reads exact slices back by id, capped at 4,000 chars per call with position and total stated, scoped to the current chat only (another chat's receipt id refuses identically to an unknown one). Small results stay inline exactly as before, and the lean CLI gets neither receipts nor `recall_get`.
- **OOPBoT home context (`~/.oopbot`), stage B:** persistent (RPC) sessions now load the home's root `AGENTS.md`, `MEMORY.md`, `USER.md`, and `IDENTITY.md` into the system instruction, so the agent actually knows the instructions, memory index, profile, and persona you edit there. Loading is capped by the engine — 4,000 characters per file, 16,000 combined — and a truncated file says so in-context with its full address instead of bloating silently or pretending to be complete. `memori/` is not loaded wholesale (it is searched/read on demand), a foreign workspace's `AGENTS.md` is never picked up this way, and the lean CLI is not burdened with any of it. The section is rebuilt from disk whenever a session is loaded (new/switch/fork/clone), so editing `USER.md` is reflected in the next session without restarting the engine.
- **OOPBoT home workspace (`~/.oopbot`), stage A:** the sidebar now pins an **OOPBoT** entry from first install, and a chat with no workspace chosen starts in `~/.oopbot/workspace/` instead of littering Termux's home (an existing last-opened workspace is not hijacked). On host start the engine seeds the home create-if-absent — `workspace/`, `memori/` (`harian/`, `orang/`, `grup/`, `topik/`), `data/`, and root `README.md`/`AGENTS.md`/`MEMORY.md`/`USER.md`/`IDENTITY.md` — never overwriting edits, and re-seeding is a no-op. The pinned workspace's Explorer opens on the new allowlisted `oopbot` files root (`~/.oopbot`, engine-resolved like `home`/`shared`), so the `.md` files and `memori/` beside `workspace/` are visible at once. Nothing moves: auth, sessions, settings, engines and extensions already lived in `~/.oopbot` as the engine config dir and stay exactly there; the seeded README says so and warns against sharing them. Loading the home `.md` files into agent context is a later stage.

## [0.5.37] - 2026-12-24

### Added
- **ACP agents can propose, list, and cancel schedules:** external ACP engines were only ever woken by schedules, never able to ask for one. The ACP bridge now advertises an `oopbot-schedules` MCP server (`oopbot --mode mcp-schedules`, the same schedule tools as the native persistent agent) in `session/new`/`session/load`; its calls forward over a token-guarded local socket to the bridge and on to the app over the same `"schedules"` channel, so proposal approval cards and app-side ownership verification (another chat's schedule is neither listed nor cancellable, foreign and unknown ids refuse identically) apply unchanged. If the socket cannot open, the session still runs without schedule tools.
- **Schedule mirror in the engine:** the persistent agent can now see and cancel its own schedules instead of only proposing new ones — `list_schedules` returns the schedules this chat owns (created from it, recorded at proposal-approval time even for fresh-chat runs, or bound to run in it) and `cancel_schedule` deletes one by id, both over the same `"schedules"` channel with the app still owning the database and alarm. Ownership is verified app-side from the active session file (the agent never supplies a session id), checked and deleted under the repository lock, so another chat's schedule is neither listed nor cancellable from here — unknown and foreign ids refuse identically; no approval card is shown for cancelling your own. Database schema v5 adds `creator_session_path`.
- **Surface profiles pinned:** the two faces of the one binary are now an explicit contract (`interfaces::profile`) instead of implicit dispatcher branches — RPC persistent-agent (`rpc` / `host rpc`: long-lived resumable session, steering queue, wakeup, UI dialogs, transparent idle parking) vs lean CLI (REPL/single-prompt: ephemeral, exit means done, no cross-process queue/wakeup, no stop-idle), with `catalog`/`scan-models` and non-rpc host sub-modes neutral utilities. The dispatcher branches through the profile and a mode-matrix test pins every mode's profile; no mode's behavior changes.

### Fixed
- **Overlap/misfire labels say what actually happens:** "Queue once" coalesces every extra trigger into one follow-up run, and the merged triggers used to vanish with no run-history row — they are now recorded as **Merged** (`coalesced`), like Skip already recorded its drops. The schedule editor now captions each overlap/misfire choice (merge vs drop, a run waiting for a free slot counts as active, Run once runs late once then jumps ahead instead of replaying missed triggers), the exact-alarm caption states both grace windows (5 minutes exact, 20 inexact) and that the window is judged when the trigger is claimed, and the `propose_schedule` tool description teaches the same semantics.
- **Scheduled runs queue behind a busy session instead of steering into it:** a schedule firing while its reused session was mid-turn sent its prompt as a steer into the user's turn, so the run summary could be the user's reply and a run timeout aborted the user's turn. The scheduled prompt now queues as a follow-up — its own turn after the running one — its summary is read only from after its own prompt item, and a timeout or cancel while it is still queued withdraws just that queued prompt (`remove_queued_follow_up`, native and ACP engines) without touching the user turn or its background tasks. If the turn ahead ends without draining the queue, the run fails explicitly instead of claiming that turn's result.
- **Idle parking respects queued work:** a hidden chat whose engine held queued steering/follow-up messages could be parked after the idle delay (or to make room), discarding the queue, since parking only checked that no turn or background task held the engine. Parking now decides from one pure predicate — shown, turn running, queued work, and background/wakeup alive each block it — used by both the idle timer and making room; the idle delay and its default are unchanged.

## [0.5.36] - 2026-12-22

### Fixed
- **Shell timeout semantics unified:** `run_shell` silently clamped an invalid `timeout_secs` (0 became 1, `"abc"` became 60), hiding caller mistakes, while `background_start` rejected invalid values. Both now reject: absent keeps the 60-second default, a present value must be an integer 1–600, and the rejection teaches using `background_start` beyond that.
- **Commit tab whitespace toggle race:** toggling ignore-whitespace quickly could end showing the older mode, because whichever load finished last won. Only the newest load may now write the tab state (success, failure, or not-found), and asking again for the mode already shown cancels a load in flight for the other mode.
- **Connection-lost banner is dynamic:** "Lost the connection to Termux" was saved as a permanent timeline notice, so it stayed in the chat (and came back on every reload) long after reconnecting, stacking one copy per drop. It is now connection state: one banner while the connection is actually down, gone as soon as the engine is Ready again (the Failed/Exited banners speak instead when reconnecting gives up), never saved, and banners saved by older versions are dropped on restore instead of restored.
- **Shell timeout teaches instead of going silent:** `run_shell` already took `timeout_secs` (default 60, max 600), but its description never said when to raise it and a timeout discarded all output with a bare error. The description now teaches raising `timeout_secs` or using `background_start` for unbounded work, a timeout error carries the partial stdout/stderr plus that guidance, and the whole process group is killed so grandchildren do not run on orphaned.

### Added
- **Files context menu motion:** the long-press menu now grows out of its anchor corner with a soft spring overshoot and shrinks away on close (Hyprland-style), instead of popping in and out; the system animator duration scale still governs it.
- **Git workspace invariant tests:** `GitWorkspace` now has unit tests pinning that a loaded Changes diff carries its exact request and sends its fingerprint only for that same request, that an unforced refresh inside the freshness cooldown does not fetch (while force or expiry does), and that a first-load failure shows Failed while a host exception after a load keeps the shown diff — unlike a `GitReply.Failed`, which replaces it.
- **MIT license:** the repository now carries a root `LICENSE` (MIT, Copyright (c) 2026 Ahmadfauzi34), with matching `license = "MIT"` metadata in `Cargo.toml` and `android/host/package.json`; third-party components keep their own licenses (`android/LICENSE`, `android/app/src/main/assets/licenses/`).

## [0.5.35] - 2026-12-21

### Fixed
- **Upload finalization hang (#128):** an upload raced to 100% and then hung forever, the file never landing — `InputStream.readNBytes` answers EOF with an empty array, never null, so the one-chunk lookahead that marks the final chunk waited for a null that never came and sent empty non-final chunks at 100% indefinitely. An empty read now reads as the end, in the SAF adapter and in the upload loop itself. Follow-up from external review: the chunk reader no longer uses `readNBytes` (API 33+, minSdk 29 — it would have crashed older devices), the engine refuses empty non-final chunks so an old client can't ack-loop, share copies are dropped on failure/cancel instead of waiting for the sweep, a second transfer tap now says why nothing happened, and upload names are sanitized before they land. The progress throttle also resets when a transfer ends, so a fast next transfer never loses its first update to the previous one's window.

## [0.5.34] - 2026-12-21

### Fixed
- **Transfer speed (#123):** TCP_NODELAY on both ends of the host socket and upload fsync only on the final chunk (temp+rename stays atomic) — local upload of 32 MiB went from 27.7 to 169 MiB/s; the transfer bar now shows percent and size.

### Changed
- **Codebase maintenance after the file-manager series (#124–#126):** documentation synced with the code (changelog, host/ui contracts, README), the files operations split into per-family modules (trash/transfer/write/chunk/search) and the files tests moved to their own module — pure moves with identical test inventories, no behavior change.

## [0.5.33] - 2026-12-21

### Added
- **Edit text files in the app (#119):** files up to 2 MiB open in an editor with a dirty draft that survives tab switches; saving is atomic and detects the agent writing the same file meanwhile by content hash, offering overwrite or reload instead of silently clobbering. Closing a dirty tab asks first on every close path.
- **Share, download and upload (#120):** share or open a file with another app, download it through the system file picker, or upload an Android file into the current folder (32 MiB maximum, chunked, overwrite refused). A third root browses shared storage (`/sdcard`) through the same engine allowlist.
- **Search and auto-refresh (#121):** search names or file contents in the active root with honest caps (200 results, visited/time budgets, truncated stated); the Files panel refreshes expanded folders every five seconds while visible and resumed, preserving expansion, selection and drafts.

### Fixed
- **Paste says where it goes (#118):** the clipboard bar reads "Paste to top" with a hint to long-press a folder to paste into it; moving a file onto its own place is a successful no-op instead of a name-taken error, a stalled folder no longer holds back the rest of the tree, and the unit-test task has a ten-minute timeout so a hung test fails visibly.

## [0.5.32] - 2026-12-20

### Added
- **Files is a general file manager (#113–#116):** browse the chat workspace or the Termux home folder (root chosen from an engine-validated allowlist, never a client-supplied path for home; remote workspaces refuse the home root). Long-press any entry for a context menu: new folder/file in context, rename (atomic no-replace, overwrite and symlink targets refused), properties. Multi-select with trash, cut, copy and paste within one root; delete moves to a trash outside the repository (workspace trash lives under the Termux home, so git status stays clean) with the origin recorded, restore back to the origin (a conflict is reported, never overwritten), and permanent delete or empty-trash only from the trash panel after confirmation. Symlinks are moved as links, never followed; copy/move into itself, special files in a copied folder, and touching the trash itself are refused.

### Changed
- **Syntax palette matches the owner's VS Code colors (#111):** keywords, numbers and operators gold `#E5C07B`; strings, properties and tags red `#E06C75`; functions, variables and types blue `#61AFEF`; comments gray `#5C6370` — the same fixed palette in the file viewer, diffs and chat code blocks, across themes.

### Fixed
- **HTML and twelve more grammars highlight (#112):** html, markdown (block), sql, scss, vue, graphql, proto, cmake, scala, haskell, elixir, zig and diff join the tree-sitter grammar set, so those files no longer render plain. Embedded CSS/JS injections are not supported yet.

## [0.5.31] - 2026-12-20

### Changed
- **Changes sheet tap targets (#108, #109):** the diff chevron is a 48dp target with an expanded/collapsed state for screen readers; tapping a file's name expands or collapses its diff, tapping the +added/-removed figure or long-pressing the row opens the tool call.

## [0.5.30] - 2026-12-19

### Fixed
- **Stale sheet decision pinned (#104):** the rule for when a sheet dismisses because its target vanished is one pure function with a matrix test; a widget sheet that vanished stays dismissed by decision.
- **Held unnamed turn dropped on process close (#105):** a turn held for an unnamed chat no longer outlives its process; main-thread log assertions added.

### Changed
- **Compose harness spike (#106):** first Compose UI test under Robolectric (Changes sheet expand/collapse), with the native-highlighting boundary documented.

## [0.5.29] - 2026-12-15

### Added
- **Changes sheet expandable diff (#102):** each edited file in the Changes sheet gets a chevron (`>` / `^`) that expands that edit's diff in place and collapses it again; tapping the path still opens the tool call. Large writes are capped at 300 shown lines with the rest counted in a note. Trailing blank lines and CRLF endings are counted exactly, and a file of one blank line shows as one blank line.

### Changed
- **PLW calibration pruned (#101):** stale TermuxBuild suppressions removed.

## [0.5.28] - 2026-12-11

### Changed
- **Inbox hide-only (#99):** switching in-app notifications off stops new inbox entries and hides the pill, but keeps the history; only clearing empties it.
- **Unknown subagent status (#99):** a status this app doesn't know stays listed under its own "Unknown status" group instead of vanishing or counting as finished; unknown statuses and id-less runs are logged.
- **Main-thread contract checked (#99):** the inbox and notification classes log main-thread violations and throw for them in debuggable builds; release only logs.

### Fixed
- **`agent/` bedah closure (#96–#99):** RPC timeout covers sending, timeline deep-copies extension payloads, keep-alive sync retries instead of hot-looping; decoder gaps (trailing fold, partial JSON literals, cost/diff figures, extension-message waiters); notification identity for unnamed chats (unique tag per process, per-chat tap target, silent repost once named) and explicit service actions; visibility and no-deadline trade-offs written down.
- **ktlint owns unused imports (#94)** and **stale widget sheet dismisses (#95)**; PLW calibration refreshed (#93).

## [0.5.27] - 2026-12-10

### Added
- **Changes tab in the composer strip (#91, #92):** native tab beside Subagents showing the files the agent edited in this chat (from timeline history, not git), with a sheet listing the files and their tool calls; round-2 follow-ups pin the `hadResult` invariant with a test proven by a negative control, document the three patterns, and close small UI findings.

### Changed
- **Pi is now engine (#88):** renamed the legacy "Pi" name to "engine" across comments, strings, and identifiers (the agent engine is native Rust, not the old Pi agent).

### Fixed
- **interact.rs review closure (#81–#85):** closed review findings on the `ask_user`/`notify_user` dialog path, including payload truncation, poisoned `OUTPUT_SINK` handling, and remaining review notes.
- **Extension UI dialog lifecycle (#86, #87):** anchor extension notices by message key so reload keeps them above the turn's later messages; cancel the dialog when the engine stops waiting on it.
- **Files panel `lose()` classification (#89, #90):** only `remote_*` codes lose the file tree; remote `lose()` branches covered by tests.

## [0.5.26] - 2026-12-02

### Changed
- **Conventional Agent Prompts, Focused Tool Surface & Prompt Diet (#78, #79):**
  - Unified CLI (`default_system_instruction`) and RPC/Android (`default_rpc_system_instruction`) on a shared concise English system prompt with session-start UTC clock grounding (`current_utc_timestamp_context`) and user-language response guidance.
  - Standardized all built-in and plugin tool descriptions/schemas to concise English, added optional 1-indexed inclusive `start_line`/`end_line` slicing (plus tolerant `offset`/`limit` aliases) to `read_file`, and added tolerant parameter aliases (`old_text`/`old_string` in `edit_file`, `snake_case` aliases in `propose_schedule`) with conflict rejection.
  - Split multiplexed `todo` into strictly-typed `task_create`, `task_update` (with `status="deleted"` unlinking `blockedBy`), `task_list`, and `task_get` tools while preserving full backwards compatibility with Android `todos` widget and legacy `"todo"` branch replay.
  - Split multiplexed `background` into `background_start`, `background_output` (merging event-driven `wait_timeout_secs`/`pattern` with `since_byte` cursor scoping and output filters), `background_list` (`clear_finished`), and `background_kill`.
  - Applied Unix-first shell slimming to `run_shell` and added `ripgrep` (`rg`) to both F-Droid (`TermuxSetup.kt`) and Google Play (`oopbot-setup.sh`) Termux bootstrap setups.
- **Android Strict 0-Cycle DAG Architecture & Flattened `app.oopbot` Package (#73, #74, #75, #76):**
  - Enforced a strict 9-layer, 0-cycle Android Kotlin package DAG via `android/scripts/check-layering.py` in CI (`Layer 0 core/` through `Layer 8 app entry`, separating `AppGraph` and `UiGraph`).
  - Renamed Android `applicationId` and Kotlin/AIDL/JNI package from `io.jeph.oopbot` to `app.oopbot` and flattened Kotlin source roots (`android/app/src/{main,test,debug,release}/kotlin/*`).

### Fixed
- **Schedules Runtime Hardening (#77):**
  - Hardened scheduled run notification/inbox title sanitization, synchronous `ScheduleAlarmReceiver` enable/disable ordering inside `AlarmScheduler.sync`, dead-session cleanup (`SessionRepository.lastSyncedAt`, `AgentRegistry.hasSession`, `ScheduleDbStore.clearSessionPaths`), `OopbotSchema` v3 `schedule_runs.cwd` navigation, non-clobbering `recordInstantRun` for `Skip`/`Missed` outcomes, live minute clock in Settings, and `OopbotSqlException` handling.

## [0.5.25] - 2026-12-02

### Added
- **Scheduled Prompt Framing & `SCHEDULED` Chat UI Badge (#72):**
  - Added `ScheduledPromptEnvelope` (`format()` / `parse()` / `displayTitle()`) so `AgentProcessJobExecutor` wraps non-slash-command scheduled prompts with structured metadata (`[Scheduled: <name>]`, trigger, ISO-8601 fired-at timestamp, and automated-source note), enabling both native OOPBoT and external ACP agents to distinguish automated scheduled runs from live interactive user input.
  - Updated `UserMessage` to render a clean `SCHEDULED · <name>` header and clean body/copy text, and updated `sessionTitle`, `chatTitle`, and `ArchiveScreen` search/TalkBack labels to extract the single-line `[Scheduled: <name>]` header.
- **Explicit Agent Target Chat Choice (`targetChat`: `"current"` vs `"new"` — #72):**
  - Updated `propose_schedule` (`src/plugins/schedules.rs`) to expose a required `targetChat` (`"current"` | `"new"`) enum and system-prompt guidance so the agent can choose whether a schedule runs in its own current chat or opens a clean new chat (while retaining backwards-compatible `reuseSession` alias and cross-workspace guardrails).
  - Updated Android `ScheduleProposalParser` and `ScheduleProposalCard` to accept `targetChat` and always display an explicit target badge (`Reuses this chat` vs `New chat`).

### Fixed
- **Schedules UI Persistence, Validation & Timezone Clarity (#72):**
  - Moved `toggleScheduleEnabled`, `persistDraft`, and `deleteScheduleJob` onto `AppGraph.scope` (`Dispatchers.IO`) with `OopbotSqlException` handling and a `deleting` concurrency guard so navigating back or rotating never cancels SQLite writes.
  - Kept `ExactTimingSection` visible when the job list is empty, initialized `canScheduleExact` synchronously to eliminate `Active` → `NeedsPermission` flashes, appended non-local Cron timezone suffixes with a device-timezone reset chip, enforced cross-workspace `sessionCwd` / `resolveReusableSession` guardrails, added inline Interval bounds errors, preserved custom `maxRunSeconds` chips, made `ScheduleRunsScreen`'s Enabled row full-row toggleable, and added `rememberMinuteClockMillis()` for live timestamps.

## [0.5.24] - 2026-12-01

### Added
- **Agent-Driven Scheduling (`propose_schedule` + `ScheduleProposalCard`, Phase 2D — #71):**
  - Added built-in Rust `SchedulePlugin` (`oopbot-schedules`) with Gemini-compatible `propose_schedule` tool, `Tool::preview()`, CLI fallback error, and `oopbot_channel` topic `"schedules"` (`propose` / `response` / `cancel`) RPC bridge with RAII `PendingScheduleRequestGuard` cancellation.
  - Added Android `ScheduleProposalParser`, `ScheduleProposalCard` approval dialog above the chat composer (with non-local timezone badge, deferred `Interval` anchoring at Allow time, approval-time `Once` expiry verification, and workspace/session guardrails), `processScope` + `NonCancellable` connection-bound approval delivery, and ref-counted `suppressScheduleProposals()` lease during headless scheduled runs.
- **Persistent Agent Scheduler, UI & Exact Timing (Phases 2A–2C — #66, #68, #69, #70):**
  - Added KeepAlive-gated background Termux RPC launch bridge (`ProcessLaunchOptions`, `AgentProcess.promoteToBackground()`, `HostClient` background launch authorization).
  - Added SQLite-backed persistent scheduler core (`ScheduleDbStore`, `ScheduleCalculator`, `ScheduleRepository`, `AlarmScheduler`, `ScheduleRunner`, `AgentProcessJobExecutor`) supporting interval, cron, and one-shot jobs with overlap/misfire policies, boot recovery, and per-run timeouts.
  - Added Schedules management screen, job editor, run history UI, and opt-in Exact timing (`SCHEDULE_EXACT_ALARM`) toggle in Settings.
- **3-State Standby Foreground Mode & Smart WakeLock (#65):**
  - Split `AgentService` / `KeepAlive` into `Active` (foreground + partial wake lock) and `Standby` (foreground with zero wake lock) modes with `StandbyBootReceiver` auto-restore.

### Performance
- **Fast-Path Git Diff & Persistent `ExplorerCache` (#64):** Added persistent explorer cache and uncommitted git diff fast-path across Android Explorer and native Termux host.

## [0.5.23] - 2026-11-26

### Performance & Reliability
- **Bounded & 3-lane Native Termux Git Host (`src/interfaces/host/git.rs`):**
  - Routed every git subprocess through `run_git_bounded` (`process_group(0)` isolation, full process-group `SIGKILL` with `kill -0` verification retry, bounded reader join on both timeout/overflow [`200ms`] and success [`2s`] paths, and explicit `SpawnFailed` / `git log` `TooLarge` error surfacing).
  - Bounded diff parsing via `parse_git_diff_bounded` (`1 MiB` per-file early hunk drop, `7 MiB` total retained cap, exact CRLF byte accounting via `split_inclusive('\n')`, and `-c diff.renameLimit=200`).
  - Split `handle_git_mode` into 3 isolated, panic-resilient, queue-bounded (`32` queued/lane with immediate `code: "failed"` backpressure) worker lanes — `detect` (2), `commits` (2), and `heavy` (2) — so slow diffs or commits never block repo detection or commit lists.
- **Android Explorer / Git Changes Render Optimization (`android/.../ui/`):**
  - Paused off-screen `CircularProgressIndicator` redraws in `PaneExplorer` via `LocalSpinnersAnimate`, and suppressed duplicate toolbar spinners during initial loading.
  - Replaced full-pane `BoxWithConstraints` subcomposition in `ChangesPane` with `Modifier.onSizeChanged` and replaced `IntrinsicSize.Min` + per-row `Canvas` in `CommitsSection` with `Modifier.commitGraphRail` (`drawWithCache`, RTL-aware) + `LazyColumn` `contentType`.
  - Marked `DiffRowStyle` `@Immutable`, memoized `AnnotatedString` rows in `DiffView`, and switched Tree-Sitter diff highlighting to lazy visible + ±1 neighbor highlighting with `HighlightCache.shared` reuse and a `120_000`-char per-side budget (`DiffDocument.kt`).

### Fixed
- **Tolerant `tabs.json` Recovery (`src/session/tabs.rs`):** Recovers healthy tab entries individually on partial corruption, remaps `active_index` to the nearest surviving tab, and reserves `.corrupt-<ts>.bak` backups atomically (`hard_link` / `O_CREAT|O_EXCL`) without clobbering existing backups.
- **CI Reliability (`.github/workflows/android-test.yml`, `android/app/build.gradle.kts`):** Cached `~/.m2/repository` and forwarded Google's Maven Central mirror URL to Robolectric unit tests to eliminate cold-cache download flakes.

## [0.5.22] - 2026-11-26

### Added
- Layer 1 `src/context/` (`ContextManager`, `ContextPolicy`, `BudgetSnapshot`, `plan_canonical_compaction_*`, `assemble_compaction_prompt_with_limit`, `rebuild_canonical_history`) with CLI `/context`, `/compact [instructions]`, opt-in pre-turn/mid-turn auto-compaction, and atomic `0o600` `tabs.json` persistence.
- Atomic `edit_file` tool (`src/tools/fs.rs`) with `0o600` same-directory temp writes, UTF-8 BOM and per-line mixed CRLF/LF preservation, Pi-style numbered diffs (`details.{diff, firstChangedLine, linesAdded, linesRemoved}`), and accurate Android `StepFigure` badge counts on truncated diffs.
- CLI system instruction support for active plugin guidelines and `--append-system-prompt`.

### Fixed
- Hardened context compaction and session recovery across CLI & RPC:
  - Rejected empty/whitespace-only compaction summaries without replacing conversation history (both CLI `ContextManager` and RPC `perform_compaction`).
  - Forwarded bounded recent inline images (`inlineData`) with 1-to-1 synchronized `[gambar inline #N]` labels and deferred base64 cloning for multimodal compaction summarizers while omitting them on text-only models.
  - Added fingerprint-keyed `last_context_tokens` with local token-delta calibration, apples-to-apples anti-thrash across tool steps, post-compaction `OverLimit` dispatch gating, and `/compact` `OverLimit` warnings (including no-op and error outcomes).
  - Hardened `tabs.json` loading with OOB `active_index` clamping, `next_id` normalization, `.corrupt-<ts>.bak` quarantine with preserved `load_warning` across startup `--model` overrides, and provider/API compatibility checks on restored tabs (`sync_client_to_active_tab_model_or_fallback`, `/token`, `/tab`, `/close`).

## [0.5.21] - 2026-11-20

### Fixed
- Fixed external ACP tool execution hanging indefinitely in `Running...` when an agent requested permission (`session/request_permission`):
  - `AcpRpcBridge` now emits native Android `extension_ui_request` (`select` with the agent's permission options, or `confirm` fallback) alongside `oopbot_channel` `tool_approval`, and resolves pending ACP permissions directly from Android's `extension_ui_response` (`value`, `confirmed`, or `cancelled`).
  - Normalized ACP tool arguments & `locations` (`file_path`, `CodeContent`, `CommandLine`, etc.) to OOPBoT's `path`/`content`/`command` schema, mapped `"write"`/`"shell"` kinds cleanly, and forwarded non-terminal `tool_call_update` args/output incrementally via `toolcall_end` and `tool_execution_update`.
  - Added `~/` tilde expansion in `resolve_acp_path` for `fs/read_text_file` and `fs/write_text_file`.

## [0.5.20] - 2026-11-19

### Added
- Full ACP capability & OOPBoT JSONL RPC parity in `src/interfaces/acp/`:
  - Advertised ACP client capabilities (`fs.readTextFile`, `fs.writeTextFile`, `terminal: true`) and implemented Agent → Client handlers (`fs/read_text_file`, `fs/write_text_file`, `terminal/create`, `terminal/output`, non-blocking `terminal/wait_for_exit` via `AcpResponder`, `terminal/kill`, `terminal/release`) in `client_ops.rs` with process-tree cleanup on shutdown/drop.
  - Handled extended ACP `session/update` notifications (`available_commands_update`, `session_info_update`, `current_mode_update`, `usage_update`) and `session/prompt` `usage` metadata.
  - Implemented remaining JSONL RPC commands in `AcpRpcBridge`: `steer`, `follow_up`, `prompt` `streamingBehavior`, priority `clear_queue` + `queue_update`, `set_session_name` (persisted via `session_info`), `get_commands`, `get_session_stats` (live token/cost/contextUsage metrics), `get_last_assistant_text`, `get_fork_messages`, `export_html`, `new_session`, `switch_session`, `get_modes`, `set_mode`, `cycle_model`, `cycle_thinking_level`, `set_steering_mode`, `set_follow_up_mode`, `set_auto_compaction`, `set_auto_retry`, and `extension_ui_response`.

## [0.5.19] - 2026-11-19

### Added
- Model and thinking-level selection in external ACP mode (`get_available_models`, `set_model`, `get_available_thinking_levels`, `set_thinking_level` in `AcpRpcBridge`):
  - Exposes ACP `models.availableModels` and `configOptions` (`model` / `thought_level`) plus `config_option_update` notifications.
  - Supports both explicit `session/set_config_option` thinking controls and sibling `(Low)/(Medium)/(High)/(XHigh)` model variants via `session/set_model`, infers initial thinking level from the active model name, and persists per-engine defaults in `~/.oopbot/engines/<id>/manifest.json`.
  - Updated `ModelSheet.kt` so ACP models bypass Pi's `enabledModels` filter and `ChatController.kt` so ACP switches do not overwrite Pi's native `settings.json` defaults.

## [0.5.18] - 2026-11-19

### Fixed
- Fixed external ACP engine OAuth sign-in (`oopbot host engine_login`) never presenting the authorization code input box after opening the browser: `handle_engine_login_mode` now emits `oopbot_auth_prompt` (`type: "manual_code"`) alongside `oopbot_auth_url` (and flushes non-newline-terminated CLI prompts via `spawn_login_pipe_reader`), writes the pasted code to the child's stdin, and records `authenticated: true` in `~/.oopbot/engines/<id>/manifest.json` upon success.
- Added a one-tap **Paste** button inside `TextPrompt` (`LoginSheet.kt`) for `manual_code` prompts.

## [0.5.17] - 2026-11-19

### Fixed
- Fixed external Antigravity CLI (`antigravity-termux-standalone.tar.gz`) archive extraction failing with `Binary 'bin/agy' tidak ditemukan di dalam arsip`: matched the actual archive root twin-binary layout (`agy` + `agy.va39`) while preserving `bin/` and nested-folder compatibility and ensuring `0o755` permissions on companion binaries.
- Streamed large engine archive downloads in chunks with MB progress reporting (`connect_timeout` 30s / total 600s) instead of buffering the entire payload in memory.
- Expanded Termux engine prerequisite detection & installation to include `resolv-conf`, `ca-certificates`, and `qemu-user-aarch64` (when ARM CPU lacks LSE atomics) alongside `glibc-repo`/`glibc`, and injected `PREFIX`/`TERMUX_VERSION` into engine verification, login, and ACP subprocesses launched via `RunCommandService`.

## [0.5.16] - 2026-11-19

### Added
- External ACP (Agent Client Protocol, JSON-RPC 2.0 over stdio) CLI engine bridge (`src/interfaces/acp/`) with first-class **Antigravity CLI** (`wallentx/antigravity-cli-termux` -> `agy acp`) integration ([#40](https://github.com/Ahmadfauzi34/OOPBoT/pull/40)):
  - Downloadable engine catalog and manifest store (`src/config/engines.rs`, `~/.oopbot/engines/<id>/manifest.json`).
  - Bidirectional `AcpRpcBridge` translating OOPBoT JSONL RPC commands (`prompt`, `steer`, `follow_up`, `abort`, `get_state`, `get_messages`, `get_available_models`, `set_model`, `set_thinking_level`, `new_session`, `switch_session`, `export_html`, `extension_ui_response`) and ACP events/callbacks (`session/update`, `session/request_permission` mapped to Android's native `confirm` dialog, `fs/read_text_file`, `fs/write_text_file`, `terminal/*` lifecycle with `process_kill_tree` cleanup).
  - Native Termux host installer, uninstaller, and OAuth login bridge (`src/interfaces/host/engines.rs`: `engine_install`, `engine_login`, `engine_list`, `engine_uninstall`) with staging-directory archive extraction, backup/rollback on failure, automatic Termux `glibc-repo`/`glibc` installation (`manualCommand` fallback), and `acp:<id>` routing in `oopbot host rpc`.
  - Android unified provider list & `EngineSetupSheet` (`ProvidersScreens.kt`, `ProviderRows.kt`, `EngineSetupSheet.kt`, `HostClient`, `AccountRepository`, `Preferences.activeEngine`, `AgentProcess`) supporting one-tap download/install, browser + callback-paste OAuth login (`agy acp --login`), per-session engine header persistence, and active engine toggle.

### Fixed
- Hardened session context resilience across LLM transport retries, JSONL transcript recovery, context compaction, and live session reloads, backed by regression gate tests ([#39](https://github.com/Ahmadfauzi34/OOPBoT/pull/39)):
  - Treated HTTP `408 Request Timeout`, `429 Too Many Requests`, and `529 Overloaded` as retryable alongside `5xx`/network errors across Gemini, OpenAI Chat/Responses, and Anthropic clients.
  - Sanitized orphan `ToolCall` / `ToolResult` messages (`Session::sanitize_tool_Transcript`) after crashes, partial turns, or interrupted tool batches so strict tool-pairing APIs never reject subsequent turns with `400 Bad Request`.
  - Replaced single-shot context compaction with multi-step progressive fallback (`33%` -> `50%` -> `75%` -> deterministic emergency trim when summarizer LLM calls fail) and proactive `context_warning` notifications at 85% budget usage.
  - Reloaded disk changes via `SessionStore::sync_from_disk_if_newer` before RPC turns and skipped blank/corrupt JSONL lines gracefully instead of failing entire session loads.

## [0.5.15] - 2026-11-19

### Changed
- Reorganized Rust core (`src/`) into a strict 4-layer acyclic (DAG) module hierarchy: `common/`, `config/`, `llm/` (`LlmClient`), `tools/`, headless `agent/` (`AgentHarness`), `plugins/` (`todo/`, `web_access/`, `background/`), and `interfaces/` (`cli/`, `rpc/`, `host/`, `ffi/`), with slimmed `src/main.rs` dispatcher and synchronized `AGENTS.md` contracts ([#38](https://github.com/Ahmadfauzi34/OOPBoT/pull/38)).
- Clarified `BackgroundPlugin` prompt guidelines to reserve `background` for long-running processes and use `run_shell` for short one-off commands ([#38](https://github.com/Ahmadfauzi34/OOPBoT/pull/38)).

### Fixed
- Isolated internal background auto-wakeups into a dedicated `wakeup_queue` separate from user `steering_queue`/`follow_up_queue` so system wakeups never leak into `queue_update` (Android `STEERING` card with `Edit`/`Send now`) or `clear_queue` ([#38](https://github.com/Ahmadfauzi34/OOPBoT/pull/38)).
- Added race-safe auto-dismissal (`WakeupDismissNotifier` + `dismissed_bg_wakeups`) whenever finished background tasks are observed (`output`/`wait`/`list`) or cancelled (`kill`/`clear`/`shutdown_all`/`abort`/`background: stop`), eliminating delayed ghost wakeups from instant-failing tasks, guarded by regression gate tests ([#38](https://github.com/Ahmadfauzi34/OOPBoT/pull/38)).

## [0.5.14] - 2026-11-19

### Added
- Termux internet-bound Linux CLI bundle (`aria2`, `wget`, `jq`, `dnsutils`/`dig`, `netcat-openbsd`/`nc`, `openssh`/`ssh`, `git`) installed best-effort alongside mandatory `curl` in `TermuxSetup.fdroidCommand` and `oopbot-setup.sh`.
- Multi-connection `aria2c -x 8 -s 8 -k 1M` download acceleration (with `.aria2` cleanup and automatic `curl`/`reqwest` fallback) for GitHub Releases binary downloads during both Termux setup and native `oopbot host ensure` upgrades.
- Enriched `run_shell` tool description highlighting available internet CLI utilities (`aria2c -x 8 -s 8`, `curl`, `wget`, `jq`, `dig`/`nslookup`, `nc`, `ssh`/`scp`, `git`).

## [0.5.13] - 2026-11-18

### Added
- Automatic Google Search Grounding (`google_search`) via isolated Gemini `:generateContent` sub-calls in `WebAccessPlugin` when a Google Gemini provider is connected, with dynamic **Google Search** / **OOPBoT web access** switch branding in Settings (`ExtensionsSection`).
- Multi-engine `WebAccessPlugin` fallback chain (`tavily`, `brave`, `serper`, `searxng`, DuckDuckGo HTML challenge detection, and zero-key public JSON endpoints: `ddg_instant`, `wikipedia` `en`/`id`, `github`, `hn`) with cleaned HTML page fetching.
- GNU Bash command runner (`resolve_command_shell`) preferring `$PREFIX/bin/bash`, `/data/data/com.termux/files/usr/bin/bash`, or `/bin/bash` with `-c` (falling back to `sh -c`) across `run_shell` and `background` tasks so bash builtins (`time`, `history`, `[[ ... ]]`, `pipefail`, arrays, brace expansion) work reliably.

### Fixed
- Deferred fresh-install onboarding `AutoInstall` (`RunCommandService`) until returning from Termux after copying the setup command, preventing Termux's premature `Error Code: 2 (allow-external-apps)` notification.

## [0.5.12] - 2026-11-18

### Changed
- Build and sign R8-minified, resource-shrunk, 16 KB page-aligned release APKs (`:app:assembleRelease` + `sign-release-apk.sh`) in `.github/workflows/build-termux.yml`, and guard C/C++ JNI entrypoints (`TreeSitter`, `OpenClProbe`, `LlamaServer`) under R8 full mode.
- Replace fixed `tween(220)` panel and stack transitions with `PanelFlingSpring` (`DampingRatioNoBouncy`, `StiffnessMediumLow`) in `MainScreen` and `StackTransition` ([#37](https://github.com/Ahmadfauzi34/OOPBoT/pull/37)).
- Eliminate mid-drag recompositions in `MainScreen`, `WorkspacePane`, and `FileExplorer` using `snapshotFlow`, `derivedStateOf`, and lambda state readers (`isCovered`, `isOpen`), plus offscreen `alpha` culling in `MobilePanels` ([#37](https://github.com/Ahmadfauzi34/OOPBoT/pull/37)).
- Isolate `StreamList` (`ChatStream`) from background `markdown.version` and `ChatImages.decodeVersion` updates while scrolled up (`follow == false`), and hoist static `OopbotMarkdown` lambdas ([#37](https://github.com/Ahmadfauzi34/OOPBoT/pull/37)).

### Added
- Automated Compose compiler stability and skippability verification in CI (`android/scripts/check-compose-reports.py` over `:app:compileDebugKotlin -Poopbot.composeReports=true`) ([#37](https://github.com/Ahmadfauzi34/OOPBoT/pull/37)).
- Direct Android framework `SQLiteOpenHelper` verification (`AndroidSqlDbTest`) via Robolectric 4.16.1 across API 29 (`minSdk`) and API 35 ([#37](https://github.com/Ahmadfauzi34/OOPBoT/pull/37)).

## [0.5.11] - 2026-11-18

### Added
- Zero-dependency SQLite (`oopbot.db`) persistence layer (`OopbotDatabase`, `AndroidSqlDb`, `OopbotSchema`) using WAL mode, `PRAGMA foreign_keys = ON`, and API 29-compatible FTS4 (`unicode61`) full-text search ([#36](https://github.com/Ahmadfauzi34/OOPBoT/pull/36)).
- One-time `Preferences` migration from large XML JSON blobs into `workspace_prefs` and `session_meta`, lazy `NoticeStore` migration, offline/subagent `message_cache`, debounced FTS4 archive search, and process-death recovery for `chat_drafts` and `chat_inbox` ([#36](https://github.com/Ahmadfauzi34/OOPBoT/pull/36)).
- Hierarchical `AGENTS.md` repository contracts across root, `src/`, and `android/` domains.

### Changed
- Added bounded `HighlightCache`, `ChatImages` thumbnail LRU, `SourceLinesCache`, `TableWidthsCache`, and `Modifier.layout`-based `MarkdownTable` sizing ([#34](https://github.com/Ahmadfauzi34/OOPBoT/pull/34), [#35](https://github.com/Ahmadfauzi34/OOPBoT/pull/35)).
- Annotated timeline and diff models with `@Immutable`, made `SelectionContainer` opt-in in `FileScreen`, pre-composed `SwipeAway`, optimized `OopbotSheet` close tracking, and added `BottomAnchor` revision tracking and `TransitionFrame` deferred loading ([#34](https://github.com/Ahmadfauzi34/OOPBoT/pull/34), [#35](https://github.com/Ahmadfauzi34/OOPBoT/pull/35)).

### Fixed
- Applied formal-audit hardening across `core`, `rpc`, and `host` modules and fixed the Linux zombie-process check in TypeScript helper-daemon tests ([#33](https://github.com/Ahmadfauzi34/OOPBoT/pull/33)).

## [0.5.10] - 2026-11-17

### Changed
- Cached draw allocations, annotated immutable Compose models, and tuned R8/Gradle optimization settings ([#32](https://github.com/Ahmadfauzi34/OOPBoT/pull/32)).

## [0.5.9] - 2026-11-17

### Fixed
- Stripped unsupported JSON Schema fields from Gemini tool declarations (including `background` plugin schemas) to prevent Google API schema rejection ([#31](https://github.com/Ahmadfauzi34/OOPBoT/pull/31)).

## [0.5.8] - 2026-11-17

### Added
- Modularized `BackgroundPlugin` with automatic session wake-up notifications and `interact` tools across plugins and RPC ([#30](https://github.com/Ahmadfauzi34/OOPBoT/pull/30)).

## [0.5.7] - 2026-11-17

### Changed
- Completed multi-stage removal of legacy Pi JS extensions, Node host fallback, and `pi-coding-agent` assets ([#29](https://github.com/Ahmadfauzi34/OOPBoT/pull/29)).
- Renamed remaining internal packages, wire protocol identifiers, JNI symbols, native libraries, UI theme/resources, and helper scripts from `Pipkin`/`Pi` to `OOPBoT`/`oopbot` ([#29](https://github.com/Ahmadfauzi34/OOPBoT/pull/29)).

## [0.5.6] - 2026-11-16

### Added
- Extracted `TodoPlugin` into `src/plugins/todo.rs` with full capability support and session persistence ([#27](https://github.com/Ahmadfauzi34/OOPBoT/pull/27)).
- Enabled `:app:ktlintCheck`, `:app:detektDebug`, `:app:detektDebugUnitTest`, and `HostModelsWireContractTest` gates in Android CI ([#23](https://github.com/Ahmadfauzi34/OOPBoT/pull/23)).

### Changed
- Modularized Rust `src/rpc/` and `src/host/` components and resolved Clippy warnings ([#24](https://github.com/Ahmadfauzi34/OOPBoT/pull/24)).

### Fixed
- Hardened error handling across LLM clients, host bridge, RPC, FFI, and `TodoPlugin` batch/payload invariants ([#28](https://github.com/Ahmadfauzi34/OOPBoT/pull/28)).
- Disambiguated duplicate model display names in `ModelSheet` ([#26](https://github.com/Ahmadfauzi34/OOPBoT/pull/26)).

## [0.5.5] - 2026-11-13

### Fixed
- Enforced `>= 0.5.5` strict semver version guards and sanitization across Termux bootstrap, `ensure`, and RPC handshakes, with `ETXTBSY` retry on binary version checks ([#19](https://github.com/Ahmadfauzi34/OOPBoT/pull/19), [#20](https://github.com/Ahmadfauzi34/OOPBoT/pull/20)).
- Implemented non-blocking `RpcRuntime` cancellation (`abort`/`steer`), full session history rebuild, and test isolation ([#21](https://github.com/Ahmadfauzi34/OOPBoT/pull/21)).
- Resolved host utility, multi-provider auth/model scan, OpenAI `/responses`, native `pty_unix`, local model sync, session metadata, path containment, and plugin child-kill / live-widget regressions, backed by live binary wire tests ([#22](https://github.com/Ahmadfauzi34/OOPBoT/pull/22)).
- Fixed `$` escaping in `BOOTSTRAP` so exported `OOPBOT` paths resolve properly in Termux ([#18](https://github.com/Ahmadfauzi34/OOPBoT/pull/18)).
- Added Android unit test workflow in GitHub Actions ([#19](https://github.com/Ahmadfauzi34/OOPBoT/pull/19)).

## [0.5.4] - 2026-11-11

### Added
- Unified the agent execution loop so RPC `execute_prompt` delegates to `GeminiAgent::chat_turn` with `RpcUiState`, `RpcEventSink`, `RpcApprover` (`tool_approval` protocol), non-blocking reader task, and selective dangerous command approval ([#14](https://github.com/Ahmadfauzi34/OOPBoT/pull/14), [#15](https://github.com/Ahmadfauzi34/OOPBoT/pull/15), [#16](https://github.com/Ahmadfauzi34/OOPBoT/pull/16), [#17](https://github.com/Ahmadfauzi34/OOPBoT/pull/17)).
- Implemented native file explorer, folder browser, git host, terminal modes, and `pipkin_channel` extension event routing ([#7](https://github.com/Ahmadfauzi34/OOPBoT/pull/7), [#8](https://github.com/Ahmadfauzi34/OOPBoT/pull/8), [#9](https://github.com/Ahmadfauzi34/OOPBoT/pull/9)).
- Migrated Android UI branding, config paths, `SharedPreferences`, `TermuxBuild`, and setup scripts toward OOPBoT ([#5](https://github.com/Ahmadfauzi34/OOPBoT/pull/5), [#6](https://github.com/Ahmadfauzi34/OOPBoT/pull/6), [#10](https://github.com/Ahmadfauzi34/OOPBoT/pull/10), [#11](https://github.com/Ahmadfauzi34/OOPBoT/pull/11), [#12](https://github.com/Ahmadfauzi34/OOPBoT/pull/12), [#13](https://github.com/Ahmadfauzi34/OOPBoT/pull/13)).

## [0.5.3] - 2026-11-09

### Fixed
- Returned `piVersion` in host `ensure` output, validated `oopbot` version in `HostLauncher`, and escaped `$PREFIX` in `fdroidCommand` ([#4](https://github.com/Ahmadfauzi34/OOPBoT/pull/4)).

## [0.5.2] - 2026-11-09

### Added
- Native Tokio host daemon eliminating the Node.js Termux runtime requirement ([#3](https://github.com/Ahmadfauzi34/OOPBoT/pull/3)).
- Pure OOP plugin architecture with dynamic extension registry and multi-provider neutrality across Gemini, Anthropic, OpenAI, OpenRouter, DeepSeek, Kimi, and Z.ai.
- Persistent context-window token counts and cost across RPC sessions.

### Fixed
- Used `x-goog-api-key` for native Google AI Studio endpoints.

## [0.5.1] - 2026-11-08

### Changed
- Decoupled Android and Termux host setup from `@earendil-works/pi-coding-agent`.

### Fixed
- Added `gh release download` fast path in `PinnedSources` and pinned Gradle 9.8.2 CI installation.

## [0.5.0] - 2026-11-08

### Changed
- Switched chat model selection to live auto-scanned models from configured provider tokens, removing hardcoded chat models.

### Fixed
- Prevented sending `Authorization: Bearer` headers to Google Generative Language API endpoints.

## [0.4.0] - 2026-11-08

### Added
- Concept 2 Termux Rust Host integration (`oopbot --mode rpc` + `oopbot-sdk`).

## [0.3.1] - 2026-11-07

### Added
- Live `/scan` and `/token` provider model discovery and FFI `scan_models` / `set_provider` bindings.

### Fixed
- Standardized CI output to `arm64-v8a` APK discovery across `app/build`.

## [0.3.0] - 2026-11-07

### Added
- Integrated the Jetpack Compose Android app under `android/` with `liboopbot.so` JNI bridge and GitHub Actions APK CI.

## [0.2.0] - 2026-11-07

### Added
- Hybrid Rust core (`liboopbot.so` + CLI), tabbed sessions, model catalog, and collapsible step folding.

## [0.1.0] - 2026-11-07

### Added
- Initial clean release of the OOPBoT Termux Rust agent harness.

[Unreleased]: https://github.com/Ahmadfauzi34/OOPBoT/compare/v0.5.12...HEAD
[0.5.12]: https://github.com/Ahmadfauzi34/OOPBoT/compare/v0.5.11...v0.5.12
[0.5.11]: https://github.com/Ahmadfauzi34/OOPBoT/compare/v0.5.10...v0.5.11
[0.5.10]: https://github.com/Ahmadfauzi34/OOPBoT/compare/v0.5.9...v0.5.10
[0.5.9]: https://github.com/Ahmadfauzi34/OOPBoT/compare/v0.5.8...v0.5.9
[0.5.8]: https://github.com/Ahmadfauzi34/OOPBoT/compare/v0.5.7...v0.5.8
[0.5.7]: https://github.com/Ahmadfauzi34/OOPBoT/compare/v0.5.6...v0.5.7
[0.5.6]: https://github.com/Ahmadfauzi34/OOPBoT/compare/v0.5.5...v0.5.6
[0.5.5]: https://github.com/Ahmadfauzi34/OOPBoT/compare/v0.5.4...v0.5.5
[0.5.4]: https://github.com/Ahmadfauzi34/OOPBoT/compare/v0.5.3...v0.5.4
[0.5.3]: https://github.com/Ahmadfauzi34/OOPBoT/compare/v0.5.2...v0.5.3
[0.5.2]: https://github.com/Ahmadfauzi34/OOPBoT/compare/v0.5.1...v0.5.2
[0.5.1]: https://github.com/Ahmadfauzi34/OOPBoT/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/Ahmadfauzi34/OOPBoT/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/Ahmadfauzi34/OOPBoT/compare/v0.3.1...v0.4.0
[0.3.1]: https://github.com/Ahmadfauzi34/OOPBoT/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/Ahmadfauzi34/OOPBoT/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/Ahmadfauzi34/OOPBoT/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/Ahmadfauzi34/OOPBoT/releases/tag/v0.1.0
