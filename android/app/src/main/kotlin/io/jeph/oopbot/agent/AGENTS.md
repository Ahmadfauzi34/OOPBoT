# Android Agent Runtime & Timeline State (`io.jeph.oopbot.agent`)

## Purpose
Manages per-chat agent processes (`AgentProcess`), pooling/parking lifecycle (`AgentRegistry`), JSONL RPC communication (`RpcClient`), Android foreground keep-alive (`AgentService`, `KeepAlive`), streaming timeline models (`ChatTimeline`, `TimelineModels`), extension widgets/subagents, and user turn/dialog notifications.

## Ownership
- **Process Lifecycle & Pooling:** `AgentProcess.kt`, `AgentRegistry.kt` (implements `core/platform/AgentPoolControl`), `AgentRuntimeHost.kt`, `AgentService.kt`, `KeepAlive.kt` (implements `core/platform/KeepAliveHandle`), `StandbyBootReceiver.kt`, `AppVisibility.kt`, `RemoteOutages.kt`.
- **RPC Client & Streaming Decoders:** `RpcClient.kt`, `SessionCommands.kt`, `PartialJson.kt`, `MessageContent.kt`, `StepStream.kt`, `StepFigure.kt`, `ContextUsage.kt`.
- **Timeline & Subagents:** `ChatTimeline.kt`, `TimelineModels.kt`, `TimelineText.kt`, `LiveSubagent.kt`, `SubagentRuns.kt`.
- **Inbox & OS Notifications:** `ChatInbox.kt`, `ChatNotification.kt`, `TurnNotifications.kt`, `DialogNotifications.kt`.

## Local Contracts
- **Process Hold Grace (`holdsPi`):** `AgentRegistry` relies on `ManagedProcess.holdsPi` (`busy` or active background tasks + `releasedAfter` grace window) so the daemon/service does not drop mid-handoff between an LLM turn and a background task wakeup.
- **RPC Parity with Rust (`src/rpc/`):** All `RpcClient` commands (`prompt`, `steer`, `follow_up`, `abort`, `compact`, `get_state`, etc.) and incoming event schemas (`extension_ui_request`, `oopbot_channel`, `response`) MUST match `src/rpc/mod.rs` and `src/rpc/commands.rs`.
- **Compose Stability:** Public data models consumed by `ui/chat/` (`TimelineModels.kt`, etc.) MUST be immutable and annotated `@Immutable` when wrapping collections or sealed hierarchies so scrolling chat timelines avoid unnecessary recomposition.
- **Safe Partial JSON & Streaming:** `PartialJson.kt` and `StepStream.kt` MUST tolerate truncated/malformed JSON fragments during token streaming without throwing on the UI loop.
- **3-State Foreground Service & Smart WakeLock (`KeepAlive.kt`, `AgentService.kt`, `StandbyBootReceiver.kt`):** `KeepAlive` tracks `Active` (`acquire`, foreground + renewed partial wake lock) and `Standby` (`acquireStandby`, foreground with **zero wake lock**) separately, distinguishes desired `mode` from last-accepted `appliedMode`, serializes `AgentService.update()` IPC outside its lock, and exposes `sync()` to retry failed starts or refresh sticky policy. `AgentService` and `StandbyBootReceiver` access application state through `AgentRuntimeHost` (implemented by `OopbotApplication`) and launch intents through `core/platform/AppEntry`, keeping `agent/` free of `(root)` imports. `AgentService` checks `standbyAllowed` for `stickyMode()` and `START_STICKY` null-intent restarts, catches `IllegalStateException` (`ForegroundServiceStartNotAllowedException`) in `enterForeground()`, reconciles against `keepAlive.mode`, and stops via `stopSelfResult(startId)`.
- **Background Agent Wakeup (`AgentRegistry.kt`, `AgentProcess.kt`):** `AgentRegistry.open(..., ProcessLaunchOptions(allowBackground, engineOverride))` and `ManagedProcess.restart(allowBackground)` forward background authorization into `HostClient.openRpc(..., allowBackground = true)`, calling `ManagedProcess.promoteToBackground()` when an already-open session is foreground-waiting (`Starting`), `Installing`, `Failed`, or `Exited`. `AgentProcess.onConnectionEnded()` preserves `lastAllowBackground` on auto-reconnect so dropped background sessions never hang on `foreground.first { it }`, and `AgentProcess.connect()` fails fast on `oopbot_version` or disconnected remote hosts while in background.
- **Transcript Indexing & Inbox Persistence:** `AgentProcess` eagerly pushes non-empty transcripts into `SessionRepository.cacheMessages` on session load, move, resync, and `agent_settled`; `ChatInbox` hydrates from and persists mutations to SQLite `chat_inbox` so unread alerts survive process death.
- **Edit StepFigure Badge-Count Contract (`StepFigure.kt`):** For `"edit"` tool results, `stepFigure` MUST prefer non-negative `details.linesAdded` and `details.linesRemoved` when present (so large edits whose `details.diff` was truncated at 32 KiB still display exact `+N/-M` badges) and fall back to counting `+`/`-` lines from `details.diff` for Pi/legacy entries, always returning `null` when `failed == true`.
- **Schedule Proposal Dialog Unification (`AgentProcess.kt`, `ChatTimeline.kt`, `TimelineModels.kt`):** `AgentProcess` receives a `core/model/ScheduleProposalHandler` (implemented by `schedule/DefaultScheduleProposalHandler`, avoiding any `agent <-> schedule` cycle). Incoming `oopbot_channel` topic `"schedules"` proposals (`kind = "propose"`) bind to their originating `Connection` (re-verifying `!current.closing && connection === current` after registration to prevent `park()`/`close()` zombie dialogs), enqueue an `@Immutable` `core/model/ScheduleProposalUi` onto `ChatTimeline.dialogs` (`method = "schedule_proposal"`) with populated `title`/`message` for `DialogNotifications` and `ChatInbox`, route Allow/Reject/Cancel/subagent-stop uniformly through `AgentProcess.respondUi()` on `processScope` with `NonCancellable` post-create response delivery to `pending.connection.channel` (so UI navigation never drops persistence or replies to a reconnected `Connection`), cancel pending local timers on `kind = "cancel"` and `forgetChannel()`, and auto-reject when `suppressScheduleProposals()` has an active headless run lease.
- **Zero-Cycle Ports:** `KeepAlive` implements `core/platform/KeepAliveHandle` and `AgentRegistry` implements `core/platform/AgentPoolControl` so `data/`, `host/`, and `termux/` never import `agent/`.

## Work Guidance
- Keep `agent/` free of `(root)`, `ui/`, `schedule/`, and `workspace/` imports (`agent/` sits at Layer 4: `core/`, `host/`, `data/` only).
- Guard any new RPC event or widget parser with unit tests in `android/app/src/test/kotlin/io/jeph/oopbot/agent/`.

## Verification
- `cd android && gradle :app:testDebugUnitTest --tests "io.jeph.oopbot.agent.*"`
- Static checks: `cd android && gradle :app:ktlintCheck :app:detektDebug :app:detektDebugUnitTest`

## Child graph Index
- None (leaf domain; communicates with `src/rpc/AGENTS.md` and feeds `ui/AGENTS.md`).
