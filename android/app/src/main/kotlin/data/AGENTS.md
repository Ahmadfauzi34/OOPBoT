# Android Data & SQLite Persistence (`app.oopbot.data`)

## Purpose
Manages durable app state, session indexing, transcript caching, FTS full-text archive search, notice persistence, backup/config repositories, and preferences using framework SQLite (`oopbot.db`) alongside SharedPreferences and encrypted credentials.

## Ownership
- **SQLite Engine & Schema:** `SqlDb.kt`, `AndroidSqlDb.kt`, `OopbotSchema.kt` (v3), `OopbotDatabase.kt`.
- **SQLite Domain Stores & Indexing:** `OopbotMetaStores.kt` (`PrefsDbStore`, `NoticesDbStore`), `OopbotSessionStores.kt` (`SessionsDbStore`, `DraftsDbStore`, `InboxDbStore`), `ScheduleDbStore.kt`, `TranscriptIndexer.kt`.
- **Repositories & Settings:** `Preferences.kt`, `NoticeStore.kt`, `SessionRepository.kt`, `SessionArchive.kt`, `AutoArchive.kt`, `AccountRepository.kt`, `ConfigBackups.kt`, `BackupReceiptStore.kt`, `ExplorerCache.kt`, `ModelDefaults.kt`, `PendingReload.kt`, `EngineExtensionUpdate.kt`, `RemoteHosts.kt`, `RemotePasswords.kt`, `Workspace.kt`.

## Local Contracts
- **Framework SQLite Only (`minSdk = 29`):** `AndroidSqlDb` uses Android's zero-dependency `SQLiteOpenHelper` with `WAL` (`setWriteAheadLoggingEnabled(true)`), `PRAGMA foreign_keys = ON`, `busy_timeout = 5000`, `synchronous = NORMAL`, and `temp_store = MEMORY`.
- **FTS4 Over FTS5 & API 29 SQL Dialect:** `message_fts` uses `fts4(session_path, body, notindexed=session_path, tokenize=unicode61)` because AOSP compiles `-DSQLITE_ENABLE_FTS4` without `-DSQLITE_ENABLE_FTS5`. All SQL statements MUST stay compatible with SQLite 3.22.0 (API 29)—do NOT use `UPSERT`, `RETURNING`, `STRICT`, or FTS5 syntax.
- **SQLite Bind Limit Chunking:** Bulk `IN (...)` queries MUST chunk through `forEachSqlChunk` (`MAX_SQL_VARS = 400`) to stay under `SQLITE_MAX_VARIABLE_NUMBER = 999`.
- **Termux Source of Truth & Subagent Isolation:** Termux `.jsonl` transcripts remain canonical for live sessions. `SessionsDbStore.applySync` reconciles only `session_index` and NEVER prunes `message_cache` so cached subagent transcripts (not listed by `hostClient.sessions()`) stay intact until `purge(paths)`.
- **Cascade-Safe Scheduled Job Upserts & Run Integrity (`ScheduleDbStore.kt`):** `OopbotSchema` v3 stores `scheduled_jobs` and `schedule_runs` (`ON DELETE CASCADE`, including historical `cwd` added idempotently in v2->v3). `ScheduleDbStore.upsertJob` MUST use an explicit existence check + `UPDATE`/`INSERT`—NEVER `INSERT OR REPLACE`—so updating a job never deletes the parent row and wipes `schedule_runs` history. `clearSessionPaths` unbinds deleted sessions in chunks via `forEachSqlChunk`; `recordInstantRun` MUST preserve `scheduled_jobs.last_status = 'running'` (and respect `updateJobStatus = false`, bumping only `updated_at`) so overlap skips or misfires never clobber an active run; `recoverInterruptedRuns` reconciles both `schedule_runs` and `scheduled_jobs`. Run history is pruned to the latest `MAX_RUNS_PER_JOB = 50` rows per job.
- **Main-Thread Non-Blocking Writes:** `OopbotDatabase.enqueueWrite` serializes background mutations on a single daemon `oopbot-db-writer` thread; `NoticesDbStore`, `PrefsDbStore`, `SessionsDbStore`, `DraftsDbStore`, and `InboxDbStore` must catch `SQLException` via `OopbotSqlException`.
- **Bounded Explorer Disk Cache (`ExplorerCache.kt`):** Persists per-workspace git snapshots (`detection`, `defaultMode`, `changes` + fingerprint, `commits` + fingerprint) and file tree snapshots atomically under `cacheDir/explorer_cache/` on `Dispatchers.IO` with a `2 MiB` per-file cap, `12`-workspace LRU eviction per kind, and silent corrupt-file cleanup.
- **Canonical Session-Meta Keys:** `session_meta` rows and archive/touched marks are keyed by the canonical `~/.oopbot/system/sessions/…` spelling. `Preferences` canonicalizes archive marks at its one read point (database or XML), collapsing the pre-`system/` spelling into the canonical key at the earliest archived time, so raw readers (`ArchivedChatScreen`, `ArchivedSubagentScreen`, `ChatInbox.setArchived`) never meet a legacy key; writers (`archiveSessions`, `unarchiveSessions`, `touchSessions`, `insertLegacySessions`) collapse/delete the legacy spelling the same way (touched keeps the latest time).
- **Durable Backup Receipts (`BackupReceiptStore.kt` + `ConfigBackups.kt`, D2):** two fixed slots (create/restore) in the `oopbot` SharedPreferences, coded/versioned only (status, bound tri-state, note codes, validated name/version; never machine messages or free text), running marker committed synchronously before an operation and replaced by the terminal receipt, monotonic per-slot seq, per-field degradation named in `degradedFields`, ack marks seen without deleting or TTL; a refused write is named per slot in `BackupReceipts.writeFailed`, never silent. AppGraph wires the real store; the screen renders receipts as stamped history, live list/hold wins for current state. Serving-engine skew (D3) is classified per operation channel, coded into success receipts as warning, and restore/delete under known skew/unknown need explicit confirmation.
- **One-Time Preferences Migration & Legacy Notices:** `Preferences` atomically migrates its 7 large collection/cache JSON keys into `workspace_prefs` / `session_meta` once (`prefs_v1_migrated`) and removes those keys from XML; `NoticeStore` lazily migrates legacy SHA-256 `.json` files on read or overwrite.

## Work Guidance
- Mirror every SQL schema or query change with JVM tests against `org.xerial:sqlite-jdbc` via `JdbcSqlDb` and Android framework `SQLiteOpenHelper` via Robolectric (`AndroidSqlDbTest`) under `android/app/src/test/kotlin/data/`.
- `data/` sits at Layer 3 and depends strictly one-way on `core/` (`AgentPoolControl`, `KeepAliveHandle`, value models) and `host/` (`SessionHost`, `HostClient`); never import `agent/`, `schedule/`, `localmodel/`, `workspace/`, `ui/`, or `(root)`.

## Verification
- `cd android && gradle :app:testDebugUnitTest --tests "app.oopbot.data.*"`
- Static checks: `cd android && gradle :app:ktlintCheck :app:detektDebug :app:detektDebugUnitTest`

## Child graph Index
- None (leaf domain serving `AppGraph`, `agent/`, and `ui/`).
