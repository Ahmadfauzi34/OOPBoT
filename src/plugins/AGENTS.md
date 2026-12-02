# OOPBoT Plugins (`src/plugins/`)

## Purpose
Modular `Plugin` & `PluginRegistry` layer decoupling high-level agent capabilities (task tracking, web search/fetch, background shell execution, interactive user dialogs, and subagent coordination) from the core agent harness.

## Ownership
- **Registry & Built-in Subagent Plugin:** `src/plugins/mod.rs` (`Plugin` trait, `PluginRegistry`, `SubagentsPlugin`).
- **Web Search & Fetch Plugin:** `src/plugins/web_access/` (`mod.rs`, `engines.rs`, `html.rs`, `tests.rs`) — `WebAccessPlugin`, `WebSearchTool` (auto Google Search grounding via Gemini API when `google` provider auth is connected, Tavily, Brave, Serper, SearXNG, DuckDuckGo + automatic public JSON API fallback: DDG Instant, Wikipedia, GitHub, Hacker News), and `FetchPageTool`.
- **Background Process Runner:** `src/plugins/background/` (`mod.rs`, `buffer.rs`, `process.rs`, `tests.rs`) — `BackgroundPlugin`, `BackgroundTool`, bounded output buffers, completion callbacks (`BgCompletionEvent`).
- **User Interaction Tools:** `src/plugins/interact.rs` (`InteractPlugin`, `notify_user`, `ask_user`, `UiDialogRequest` / `UiDialogAnswer`).
- **Agent-Driven Scheduling Plugin:** `src/plugins/schedules.rs` (`SchedulePlugin`, `ProposeScheduleTool` / `propose_schedule`, `ScheduleProposal`, `ScheduleProposalResult`).
- **Todo Checklist Plugin:** `src/plugins/todo/` (`mod.rs`, `state.rs`, `actions.rs`, `format.rs`, `tests.rs`) — `TodoPlugin`, `TodoTool`, `TODO_STATE_ENTRY`, `TODO_WIDGET_KEY`.

## Local Contracts
- **Strict Modularity:** Every new high-level capability MUST live under `src/plugins/` implementing `Plugin` (not hardcoded directly inside `src/agent.rs` or `src/main.rs`). Complex plugins with multiple concerns should use a subfolder (`src/plugins/<name>/mod.rs`).
- **Truthful Prompt Advertisement:** Never advertise unregistered or unimplemented tools in `Plugin::system_prompt_append()` (e.g., `SubagentsPlugin` returns `None` until delegation tools are actually registered).
- **Schema Compatibility & English Descriptions:** Tool descriptions, parameter descriptions, and `Plugin::system_prompt_append()` guidance should use concise, conventional English (preserving existing section headings), and parameter schemas returned by `Tool::parameters()` MUST NOT include `additionalProperties` (to remain compatible with Gemini's `functionDeclarations` schema validator).
- **Legitimate Search Fallbacks (No Anti-Bot Bypass, No-Gzip Requirement):** `WebAccessPlugin` MUST NEVER attempt to solve or bypass anti-bot/CAPTCHA challenges (`HTTP 202`/`403`/`429`, `anomaly-modal`, `challenge-form`). When Google Gemini auth is configured, `google_search` grounding MUST execute inside `WebSearchTool` as an isolated `:generateContent` sub-call (`tools: [{ "google_search": {} }]` without mixing `functionDeclarations`) so Gemini 2.0/2.5/3.x and Gemma models never fail with mixed-tool HTTP 400. On DuckDuckGo HTML challenges or Gemini `429` limits, `auto` mode MUST fall back cleanly to uncompressed public JSON endpoints (`ddg_instant`, `wikipedia`, `github`, `hn`) because `reqwest` intentionally excludes `gzip` in `Cargo.toml`.
- **Branch-Replayable State:** Stateful plugins MUST emit custom entries via `state_entry_for_tool(...)` and rebuild cleanly in `on_branch_replay(branch_entries)` across resume, switch, fork, clone, and compaction.
- **Bounded Background Buffers & Safe Callbacks:** `BackgroundPlugin` MUST keep process output bounded in `buffer.rs`, trigger completion wakeup callbacks asynchronously without holding registry locks across awaits or RPC I/O, and emit `WakeupDismissNotifier` (`set_wakeup_dismiss_notifier`) whenever finished tasks are observed (`output`/`wait`/`list`) or tasks are cancelled/removed (`kill`/`clear`/`shutdown_all`) so stale wakeups cannot fire after the agent already handled them.
- **Interact & Schedules Dual-Mode Fallback:** In non-RPC CLI mode (when UI/proposal callbacks are unset), `notify_user`, `ask_user`, and `propose_schedule` MUST fail safely with clear descriptive errors (never hanging indefinitely); `SchedulePlugin` (`propose_schedule`) exposes canonical camelCase fields (`targetChat` `"current"` | `"new"`, `everyMinutes`, `triggerAt`, `overlapPolicy`, `misfirePolicy`, `maxRunMinutes`, plus legacy `reuseSession`) alongside tolerant `snake_case` runtime aliases (rejecting conflicting values) and cross-workspace guardrails, never touches SQLite or `AlarmManager` directly, and delegates final calendar validation, persistence, and explicit user approval to Android via `oopbot_channel` topic `"schedules"`.

## Work Guidance
- Use `extract_plugin_id` conventions so plugins activate seamlessly by ID, short alias, or legacy Pi extension path (`/extensions/<id>/index.js`).
- Keep widget line formatting (`render_widget`) and real-time `channel_status()` payloads aligned with Android listeners (`ExtensionWidget.kt`, `ChatTimeline.kt`).

## Verification
- `cargo test --locked plugins::`
- Full crate regression: `cargo clippy --all-targets --locked -- -D warnings && cargo test --locked -- --test-threads=2`

## Child graph Index
- None (leaf domain; `src/plugins/background/`, `src/plugins/web_access/`, and `src/plugins/todo/` are governed by this contract).
