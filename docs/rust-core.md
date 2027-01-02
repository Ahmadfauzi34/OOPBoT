---
topic: rust-core
scope: rust-core
gate: always
severity: must
actor: [contributor, agent, maintainer, release]
source: AGENTS.md before PR1 (commit/PR history)
status: active
summary: Rust core contracts moved verbatim from src/AGENTS.md.
---

# rust-core

## [RULE-028|rust-core|always|info] Purpose

Core Rust crate (`oopbot`) compiled as both the Termux CLI/daemon binary (`oopbot` via `src/main.rs`) and the Android JNI/C-ABI shared library (`liboopbot.so` via `src/lib.rs` and `src/interfaces/ffi/`). Orchestrates multi-provider LLM calls, tool execution, session/tab state, plugin lifecycles, JSONL RPC serving, and Termux TCP host bridging.

## [RULE-029|rust-core|always|info] Ownership: binary entrypoint

- **Binary Entrypoint (`src/main.rs`):** Thin mode dispatcher (~45 LOC) routing CLI flags into `src/interfaces/{cli,rpc,host}` and `src/config/`.

## [RULE-030|rust-core|always|info] Ownership: layer 3 interface adapters

- **Layer 3 Interface Adapters (`src/interfaces/`):**
  - **CLI (`src/interfaces/cli/`):** Argument parsing, `.env` loading, `--mode scan-models`, single-prompt `-p` (`mod.rs`), interactive REPL (`repl.rs`), slash commands (`slash.rs`), terminal `CliEventSink`/`CliApprover`/renderers (`ui.rs`), and env credential resolution (`credentials.rs`).
  - **RPC Daemon (`src/interfaces/rpc/`):** Asynchronous JSONL `--mode rpc` daemon for Android (`mod.rs`, `runtime.rs`, `dispatch.rs`, `turn.rs`, `slash.rs`, `session_ops.rs`, `session_store.rs`, `export_html.rs`, `events.rs`, `approver.rs`, `compaction.rs`, `providers.rs`, `tests/`).
  - **Native Host Bridge (`src/interfaces/host/`):** Zero-Node.js Termux TCP host bridge (`oopbot host <mode> <port>`).
  - **ACP External Engine Bridge (`src/interfaces/acp/`):** Agent Client Protocol (JSON-RPC 2.0 stdio) client & bidirectional OOPBoT JSONL RPC bridge (`protocol.rs`, `client.rs`, `bridge.rs`, `tests.rs`).
  - **Native FFI & Android JNI (`src/interfaces/ffi/`):** `mod.rs` (`OopbotHandle` lifecycle), `c_abi.rs` (`oopbot_*` C-ABI exports), `jni.rs` (`Java_app_oopbot_host_OopbotBridge_*` JNI exports), `dispatch.rs` (`dispatch_request` JSON router), and `tests.rs`.

## [RULE-031|rust-core|always|info] Ownership: neutral shared foundation

- **Neutral Shared Foundation (`src/common/`):** `src/common/error.rs` (`BoxError`, shared HTTP/HTML error extraction), `src/common/fs.rs` (`read_json_file`, `write_text_atomic`, `write_json_atomic`), `src/common/time.rs` (`epoch_ms`, ISO-8601 format/parse). Must remain free of domain dependencies.

## [RULE-032|rust-core|always|info] Ownership: multi-provider LLM transport

- **Multi-Provider LLM Transport (`src/llm/`):** `LlmClient` (`src/llm/mod.rs`), shared types (`src/llm/types.rs`), HTTP response/effort helpers (`src/llm/http.rs`), and isolated wire adapters (`src/llm/gemini.rs`, `src/llm/openai_chat.rs`, `src/llm/openai_responses.rs`, `src/llm/anthropic.rs`). Must NOT depend on `plugins/` or `agent/`.

## [RULE-033|rust-core|always|info] Ownership: catalog, discovery and config persistence

- **Catalog, Discovery & Config Persistence (`src/config/`):** `src/config/catalog.rs` (`ModelInfo`, `ModelCost`, `ModelCatalog`, `ProviderCatalogEntry`, glob scope), `src/config/builtin_providers.rs` (built-in provider/model definitions), `src/config/discovery.rs` (`/models` response parsing & capability inference), `src/config/engines.rs` (downloadable external ACP CLI engine catalog & `~/.oopbot/system/engines/<id>/manifest.json`), and `src/config/store.rs` (single source of truth for `auth.json` at `0o600`, `models.json`, `settings.json`, and `~/.config/oopbot/.env`). Must only depend on `src/common/`.

## [RULE-034|rust-core|always|info] Ownership: context budget and compaction

- **Context Budget & Compaction (`src/context/`):** `src/context/mod.rs` (`ContextManager`, `ContextSummarizer`, `ContextStore`, `PreparedContext`), `src/context/budget.rs` (`ContextPolicy`, `BudgetSnapshot`, `BudgetStatus`, `evaluate_budget`), `src/context/compactor.rs` (`plan_canonical_compaction`, `assemble_compaction_prompt`, `rebuild_canonical_history`, `truncate_head_tail_chars`, anti-split tool-call cut-point selection), and `src/context/tests.rs`. Must only depend on `src/common/`.

## [RULE-035|rust-core|always|info] Ownership: headless agent loop and built-in tools

- **Headless Agent Loop (`src/agent/`) & Built-in Tools (`src/tools/`):**
  - `src/agent/`: `mod.rs` (`AgentHarness`, `Agent`, `Approver`, `ChatInput`, `TurnOutcome`, `ContextSummarizer` impl, `compact_active_tab`), `runner.rs` (cancellable turn/tool loop, opt-in CLI pre-turn/mid-turn auto-compaction, & compaction summary), `events.rs` (`AgentEvent`, `EventSink`, `NoopEventSink`, `MemoryEventCollector`, `TimelineEntry`), `session.rs` (`ChatSession`, `WorkspaceTabs`, `TabsFileStore`). Must remain headless (no terminal `stdin`/`stdout` I/O and no dependency on `interfaces/` or `plugins/`).
  - `src/tools/`: `mod.rs` (`Tool`/`ToolRegistry`), `shell.rs` (`RunShell` & shell resolution/safety), `fs.rs` (`ReadFile`/`WriteFile`/`EditFile`/`ListDir`), `receipt.rs` (`ReceiptStore`/`RecallGetTool` — large-result receipts in `~/.oopbot/data/results/`).

## [RULE-036|rust-core|always|info] Ownership: wire integration tests

- **Wire Integration Tests:** `tests/host_binary_wire.rs`.

## [RULE-037|rust-core|before-edit|must] Strict acyclic layering

- **Strict Acyclic Layering (DAG):** `common/` depends on no domain modules; `config/`, `context/`, `tools/`, and `llm/` must NOT import `agent/`, `plugins/`, or `interfaces/` (`context/` must only depend on `common/`); `agent/` must NOT import `plugins/` or `interfaces/`.

## [RULE-038|rust-core|before-edit|must] Zero-OpenSSL portability

- **Zero-OpenSSL Portability:** All HTTP/TLS dependencies (`reqwest`) MUST use `rustls-tls` + `webpki-roots` (no OpenSSL) so Android (`aarch64`/`x86_64`) cross-compilation in `.github/workflows/build-termux.yml` stays self-contained for Termux.

## [RULE-039|rust-core|before-edit|must] Gemini schema sanitization

- **Gemini Schema Sanitization:** `google-generative-ai` rejects `additionalProperties` inside function declaration parameter schemas (HTTP 400). `src/llm/gemini.rs` (`sanitize_gemini_function_declarations` / `sanitize_gemini_schema`) MUST strip unsupported fields before dispatching requests, and built-in tools/plugins should avoid emitting `additionalProperties` (guarded by `plugins::tests::all_default_tool_and_plugin_schemas_are_gemini_compatible`).

## [RULE-040|rust-core|before-edit|must] FFI panic and ABI safety

- **FFI Panic & ABI Safety:** All `extern "C"` C-ABI and JNI functions in `src/interfaces/ffi/` MUST guard boundaries with `std::panic::catch_unwind`, validate null pointers/handles without panicking, and match the exact Java signatures in `android/app/src/main/kotlin/host/OopbotBridge.kt`.

## [RULE-041|rust-core|before-edit|must] Atomic file writes and credential safety

- **Atomic File Writes & Credential Safety:** Persistent config/session writes use `src/common/fs.rs` (`write_json_atomic` / `write_text_atomic`) via `src/config/store.rs` and `src/agent/session.rs` (`WorkspaceTabs::save_to_file` / `TabsFileStore` at `0o600` with surfaced errors via `AgentHarness::take_persist_error`); `WorkspaceTabs::load_from_file_checked` MUST clamp out-of-bounds `active_index`, deduplicate empty/duplicate tab IDs, normalize `next_id` without `usize::MAX` overflow, recover healthy tabs per-entry on partial `tabs.json` corruption (remapping `active_index` to the nearest surviving tab, atomically archiving the untouched original without clobbering via `hard_link` or `O_CREAT|O_EXCL` `0o600` fallback to `*.corrupt-<ts>[-<pid>-<N>].bak`, and atomically replacing `tabs.json` in-place so it is never deleted before rewrite), fall back to full-file atomic quarantine when top-level JSON is invalid or zero valid tabs remain, and always surface a recovery warning preserved in a dedicated `load_warning` slot (not erased by subsequent successful saves, including when backup fails); secrets (`auth.json`, `~/.config/oopbot/.env`, and `~/.local/share/oopbot/tabs.json`) must retain restrictive permissions (`0o600`); `auth.json` is the authoritative source for provider keys and wins over legacy copies — `models.json` MUST NOT carry credential copies (strip is pattern-based on normalized names/suffixes including web-search `*ApiKey` and an explicit suffix list (`secretKey`/`accessKeyId`/`encryptionKey`/`signingKey`/`sessionKey`/`passphrase`, never generic `*key`), plus URL userinfo/sensitive query/fragment params including scheme-relative and percent-encoded names; strip-only legacy forms migrate before strip with the same pattern strip uses (explicit suffixes, credential arrays and deep nesting, never generic `*key`); scan fingerprint is SHA-256 in `auth.json` only; legacy copies in every reader-recognized form migrate into `auth.json` without overwriting OAuth refresh-only entries, then strip, at startup and on the shared models-write helper; logout/empty-save/rotation purge legacy copies and sync the `.env` mirror; models/settings writes are `0o600` through the shared helpers); config backups MUST NOT carry credentials (`auth.json`/`.env`/`conflicts/` and known credential files excluded at any depth, every staged config JSON outside `workspace/`/`memori/`/`data/` stripped, symlinks/hardlinks skipped and named, corrupt staged config JSON excluded and named, manifest `credentialsExcluded: "known-credential-files-and-fields"` (scoped, never an absolute claim), non-JSON config formats (toml/yaml/yml/ini/conf/properties/cfg/xml) excluded and named, and inside `system/` every non-JSON file except `.md` excluded by default, archive `0o600`; restore never extracts symlink/hardlink entries and purges staged credential/`conflicts/` entries before landing, preserves current keys including legacy-only ones via migration, and strip/quarantine/chmod/preserve/cleanup failures stop honestly with retained paths named, never a silent ok; stale backup/restore staging is swept by owner pid (dead owner immediately, live owner kept at any age, unparseable names by age), restore link detection MUST fail closed, the `.env` mirror syncs before the auth write with snapshot rollback only while auth is unwritten (a failure after the auth commit never rolls the mirror back to the old key; model-copy purge runs before the auth write, root-auth purge after), and steady-state cleanup cleans the legacy root `models.json` as well as the authoritative copy); a corrupt auth/models/settings file MUST be quarantined byte-identical under `conflicts/` (`0o700`/`0o600`) with a guard receipt before any write replaces it, a corrupt `system/` copy also quarantines the stale root copy, and quarantine failure stops the write with the original untouched. Honest bound: a secret under a neutral field name is not recognized.

## [RULE-042|rust-core|before-edit|must] Context compaction and cut-point safety

- **Context Compaction & Cut-Point Safety (`src/context/` & `src/agent/`):** `plan_canonical_compaction` / `plan_canonical_compaction_with_limits` (canonical CLI history; RPC uses its own JSONL tree compaction) MUST NEVER split a `model(functionCall)` + `user(functionResponse)` pair, MUST skip no-op re-compaction on synthetic-only `[summary, ack]` history unless custom instructions are given, MUST collect bounded recent surviving `inlineData` image parts within `ContextPolicy::max_compaction_image_tokens()` into `CompactionPlan::inline_images` with 1-to-1 synchronized `[gambar inline #N]` labels while deferring base64 cloning until after prompt/budget filtering (and omit them for text-only models), `assemble_compaction_prompt_with_limit` (shared by CLI and RPC) MUST strictly cap `<previous_summary>`, `<custom_instructions>`, and the total compaction prompt within `ContextPolicy::max_compaction_prompt_chars()` (bounded by `MAX_COMPACTION_PROMPT_CHARS`, with `generate_compaction_summary_with_images_cancellable` enforcing the same active-model limit across text + attached images before dispatch), `ContextManager::prepare_or_compact` MUST reject empty/whitespace-only summaries without replacing history, and `rebuild_canonical_history` MUST preserve valid `user` -> `model` role alternation. `AgentHarness` MUST key persisted `last_context_tokens` by `last_context_fingerprint` (`model`, `base_url`, `system_instruction`, `tool_declarations`), calibrate observed counts with `last_context_estimated_tokens` deltas for newly appended messages, restore saved tab models on CLI boot only when both endpoint and model API/provider are compatible with the active provider (`sync_client_to_active_tab_model_or_fallback`, validating API/provider even when `provider_base_url` matches and falling back with a warning on mismatch), and clear mismatched/stale observations on model/provider/system-prompt switch or history replacement. Under auto-compaction (`force = false`), `ContextManager::prepare_or_compact` MUST skip wasted summarization when the retained tail alone is already `BudgetStatus::OverLimit`, and `AgentHarness` (`src/agent/runner.rs`) MUST avoid per-step `NeedsCompaction` thrashing across tool steps by comparing local estimated tokens apples-to-apples while still triggering on `OverLimit` and gating LLM dispatch if context remains `BudgetStatus::OverLimit` after preparation/compaction or summarizer failure. CLI opt-in auto-compaction (`AgentHarness::set_auto_compact(true)`) MUST remain disabled by default for RPC/FFI so RPC's JSONL tree compaction (`src/interfaces/rpc/compaction.rs`) stays isolated, and CLI `/compact` MUST preserve visual `timeline` entries via `TimelineEntry::Notice` and warn if post-compaction status remains `OverLimit` (including on no-op or error outcomes).

## [RULE-043|rust-core|release|must] Release profile

- **Release Profile:** Keep `[profile.release]` (`lto = true`, `codegen-units = 1`, `strip = true`, `panic = "abort"`) clean and warn-free under `cargo clippy --all-targets --locked -- -D warnings`.

## [RULE-044|rust-core|before-edit|must] Shell command runner

- **Shell Command Runner (`RunShell` & `Background`):** Both `src/tools/shell.rs` (`run_shell`) and `src/plugins/background/process.rs` (`background_start`) MUST execute commands via `resolve_command_shell()` (preferring `$PREFIX/bin/bash` / `/data/data/com.termux/files/usr/bin/bash` on Termux or `/bin/bash` on Linux with `-c`, falling back to `sh -c` only when `bash` is absent) so bash builtins (`time`, `history`, `[[ ... ]]`, `pipefail`, arrays) and standard Linux utilities work reliably without duplicating POSIX search tools or listing standard Linux commands in prompts.

## [RULE-045|rust-core|before-edit|must] Machine home guard

- **Machine Home Guard (`src/common/machine_home.rs` + `src/common/system_dir.rs`):** machine entries (auth/settings/models JSON, `.env`, `sessions/`, `engines/`, `extensions/`, `bin/`, `tmp/`, crash/debug logs, ACP schedule sockets) live in `~/.oopbot/system/` — the folder is the boundary, so anything under `system/`, including entries no list names yet, MUST be refused by the agent file tools (`read_file`/`write_file`/`edit_file`/`list_dir`, read included so the `auth.json` secret never enters context) and hidden from home listings; the legacy root entry names stay guarded during the transition (a root entry written by an older process is still closed and migrates on next start). `extensions/` and `bin/` are closed in full with no exception — they are code the engine runs; a future editor is a dedicated approval-gated surface, never a silent guard exception. `data/results/` and `data/log/` stay outside `system/` and visible in the Explorer, but MUST be refused to the agent's direct file/shell access (receipts only via chat-scoped capped `recall_get`). A shell/background command naming `.oopbot` or `OOPBOT_CONFIG_DIR` MUST be confirmation-gated unless every mention is an exact user-owned path (`workspace/…`, `memori/…`, a root `.md`, `data/README.md`) with no machine entry name and no expansion (ANSI-C/brace/parameter/command-substitution/glob; quotes/escapes normalized before scanning; a parent-relative entry also gates) — mention scanning cannot catch a path built without spelling either, that bound is stated, not claimed away; the file-tool guard MUST follow the effective `OOPBOT_CONFIG_DIR` as well as `~/.oopbot`; user-owned home files (`workspace/`, `memori/`, root `.md`) stay open.

## [RULE-046|rust-core|before-edit|must] System dir migration

- **System Dir Migration (`src/common/system_dir.rs`):** every machine-entry join MUST go through `system_dir`/`machine_write_path`/`machine_read_path` (writes `system/`, or the legacy root while `system` exists but is not a real directory — a write MUST NOT follow a `system` symlink out of the home; reads fall back to the legacy root only while no `system/` copy exists). Host start and self-starting CLI/RPC MUST run the locked migration before auth/settings are read: `mkdir system/` first, then the permanent `system/.migration.lock` (never deleted, never at the root), a write probe, entries renamed atomically (never copy-delete), `auth.json` last and only after the probe passes — probe failure moves nothing and login keeps the root fallback. A root copy beside a `system/` copy is never read or overwritten: `system/` is authoritative and the root copy is quarantined byte-identical under `system/conflicts/` (directories merge per file; same-name files quarantine with their relative path); nothing is auto-deleted. Stored legacy session paths (`<config>/sessions/…`) MUST be translated to `<config>/system/sessions/…` on read so app DB rows and schedule ownership stay intact without a wholesale rewrite; a custom `OOPBOT_CONFIG_DIR` migrates and guards the same but is never seeded with home furniture.

## [RULE-047|rust-core|before-edit|must] Tool-result receipts and recall

- **Tool-Result Receipts & Recall (`src/tools/receipt.rs`, `src/agent/runner.rs`):** On the RPC persistent surface with an `.oopbot` home, a tool result serializing over 4,096 bytes MUST be stored as an addressed blob under `~/.oopbot/data/results/<session-hash>/` and replaced — in the model context, the `ToolCallEnd` event, and the timeline alike — by a deterministic receipt (id, tool, bytes/lines, summary, head/tail, recall hint); a failed blob write MUST return the full result inline instead of losing it. `recall_get` returns exact slices capped at 4,000 chars with position/total/next offset, scoped to the active session only: foreign, unknown, and traversal ids refuse identically. Small results and `recall_get` itself stay inline. On surfaces without the store, an object result whose JSON serialization crosses the 100,000-byte context cap MUST shrink its longest string field (head+tail, byte-labelled, structure and other fields intact, `truncated` flipped honestly) instead of being wrapped as marked text — the marked-text wrapper is only the fallback when no string field can absorb the excess — and the guard truncate receipt line MUST ride in the result (`guard` field or wrapper text), not only in `data/log/guard.log`. The lean CLI MUST NOT register `recall_get` or install the store (results stay inline), and a non-`.oopbot` config dir gets no store.

## [RULE-048|rust-core|before-edit|must] Shared English system prompt and tool schemas

- **Shared English System Prompt & Tool Schemas (`src/agent/runner.rs`, `src/interfaces/rpc/mod.rs`, `src/tools/`, `src/plugins/`):** CLI (`default_system_instruction`) and RPC (`default_rpc_system_instruction`) MUST share `build_default_system_instruction`, emitting concise, conventional English instructions with session-start UTC timestamp (`current_utc_timestamp_context`, computed once per session to preserve prompt caching) and `"Respond concisely in the user's language"`. The RPC surface additionally appends the capped OOPBoT home context (`src/interfaces/rpc/home_context.rs`: only `~/.oopbot/{AGENTS,MEMORY,USER,IDENTITY}.md`, 4,000 chars each / 16,000 combined, truncation stated in-context, `memori/` never loaded wholesale, rebuilt on session load); the lean CLI MUST NOT load it. All tool descriptions, parameter schemas, and `system_prompt_append()` sections should stay concise and non-redundant (relying on focused single-purpose tools & JSON Schema rather than prose manuals) while preserving test-pinned Markdown headings.

## [RULE-049|rust-core|before-edit|must] ReadFile and EditFile safety

- **ReadFile & EditFile Safety, Mixed-EOL & Diff Contract (`src/tools/fs.rs`):** `ReadFile` supports optional 1-indexed inclusive `start_line`/`end_line` (plus tolerant `offset`/`limit` aliases, rejecting conflicting bounds) while keeping `content` backwards-compatible and returning `total_lines`/`truncated`. `EditFile` accepts canonical `oldText`/`newText` plus tolerant `old_text`/`new_text` and `old_string`/`new_string` aliases (rejecting conflicting aliases), MUST reject non-regular targets (`!meta.is_file()`), enforce bounded reads (`MAX_EDIT_BYTES`), create same-directory temporary files with restrictive `0o600` mode on Unix before writing and restore original permissions only after `sync_all`, preserve UTF-8 BOM and individual CRLF/LF terminators per line (including inside mixed-EOL edit spans), and emit `details.{diff, firstChangedLine, linesAdded, linesRemoved}` (with numbered diff lines free of `---`/`+++` headers) while `strip_internal_tool_fields_for_llm` strips `details` from the LLM payload for `edit_file` and task tools (`task_*` / legacy `todo`).

## [RULE-050|rust-core|before-edit|should] Work guidance: placement

- Place core LLM/provider wire logic inside the matching protocol file in `src/llm/` (`gemini.rs`, `openai_chat.rs`, `openai_responses.rs`, `anthropic.rs`), headless agent orchestration in `src/agent/`, external adapters in `src/interfaces/{acp,cli,rpc,host,ffi}/`, built-in filesystem/shell tools in `src/tools/`, model catalog / discovery / config persistence in `src/config/`, and higher-level optional capabilities inside `src/plugins/`.

## [RULE-051|rust-core|before-edit|must] Work guidance: plugin and tool traits

- Do not bypass `Plugin` / `Tool` traits by hardcoding feature logic directly into `src/main.rs` or `src/interfaces/cli/` when it belongs in `src/plugins/` or `src/interfaces/rpc/`.

## [RULE-052|rust-core|verification|should] Work guidance: test coverage

- Preserve existing `cargo test` coverage and add unit or mock-HTTP tests alongside any schema, provider, or wire change.

## [RULE-053|rust-core|verification|must] Verification: clippy

- `cargo clippy --all-targets --locked -- -D warnings`

## [RULE-054|rust-core|verification|must] Verification: cargo test

- `cargo test --locked -- --test-threads=2`

## [RULE-055|rust-core|verification|must] Verification: release cross-check

- Release cross-check (in CI `.github/workflows/build-termux.yml`): `cargo build --release --locked --target <aarch64|x86_64>-linux-android` (CI matrix)

## [RULE-056|rust-core|always|info] Child graph index

- [src/plugins/AGENTS.md](../src/plugins/AGENTS.md) — Modular `Plugin` trait, built-in `todo`, `web_search`/`fetch_page`, `background`, `interact`, `schedules`, and `subagents` plugins.
- [src/interfaces/rpc/AGENTS.md](../src/interfaces/rpc/AGENTS.md) — JSONL `--mode rpc` daemon, queue serialization, background auto-wakeup, UI dialog prompts, compaction, and session JSONL persistence.
- [src/interfaces/host/AGENTS.md](../src/interfaces/host/AGENTS.md) — Native Termux `oopbot host <mode> <port>` TCP bridge replacing Node.js host scripts.
- [src/interfaces/acp/AGENTS.md](../src/interfaces/acp/AGENTS.md) — Agent Client Protocol (JSON-RPC 2.0 stdio) client & OOPBoT RPC bridge for external CLI engines.
