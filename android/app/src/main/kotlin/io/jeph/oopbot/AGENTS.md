# Android Kotlin Application (`android/app/src/main/kotlin/io/jeph/oopbot/`)

## Purpose
Root Kotlin package for the Android OOPBoT application: dependency graph (`AppGraph`), application lifecycle (`OopbotApplication`), activities (`MainActivity`, `LauncherActivity`), and feature packages.

## Ownership & Package Map
Every feature has a strict home—do NOT place code in unrelated packages or dump helpers at the root package:
- **App Entry & Manual DI:** `OopbotApplication.kt`, `AppGraph.kt`, `LauncherActivity.kt`, `MainActivity.kt`.
- **Layer 0 Core Foundation (`core/`):** See [core/AGENTS.md](core/AGENTS.md) — zero-dependency shared models (`AppTheme`, `ExplorerModels`, `FolderDisplay`, `FolderPaths`, `Pane`, `SavedLayout`, `LocalModelSettings`, `BundledExtension`, `ScheduleModels`, `ScheduleProposalPort`) and platform primitives (`AppStrings`, `KeepAliveHandle`).
- **Agent Lifecycle & RPC State (`agent/`):** See [agent/AGENTS.md](agent/AGENTS.md).
- **Persistent Agent Scheduler (`schedule/`):** See [schedule/AGENTS.md](schedule/AGENTS.md).
- **Termux & Remote Host Transport (`host/`):** See [host/AGENTS.md](host/AGENTS.md).
- **On-Device LLM Inference (`localmodel/`):** See [localmodel/AGENTS.md](localmodel/AGENTS.md).
- **Compose Screens, Theme & Components (`ui/`):** See [ui/AGENTS.md](ui/AGENTS.md).
- **Persistent State & Repositories (`data/`):** See [data/AGENTS.md](data/AGENTS.md) (`OopbotDatabase`, `Preferences`, `SessionRepository`, `NoticeStore`, `SessionArchive`, `RemoteHosts`, `RemotePasswords`, etc.).
- **Termux Installation & Properties Setup (`termux/`):** `TermuxSetup.kt` (`DEFAULT_OOPBOT_VERSION`), `TermuxInstall.kt`, `TermuxIdentity.kt`.
- **Multi-Pane, Tabs & Terminal Workspace State (`workspace/`):** See [workspace/AGENTS.md](workspace/AGENTS.md) (`Panes`, `OpenTabs`, `WorkspaceLayout`, `FileTabs`, `CommitTabs`, `TerminalRegistry`, `TerminalSession`).
- **Tree-Sitter Highlighting Wrapper (`syntax/`):** `TreeSitter.kt`, `Grammar.kt`, `Captures.kt`.

## Local Contracts
- **Layered Architecture & Cycle Ratchet (`android/scripts/check-layering.py`):** `core/` MUST remain a zero-dependency leaf; non-UI packages MUST NEVER import `ui/*`; `ui/components/` and `ui/theme/` MUST remain pure design-system packages free of feature/domain dependencies; and mutual package cycles / non-UI root imports MUST monotonically shrink against `android/scripts/layering-baseline.json`.
- **Centralized AppGraph DI:** Long-lived stateful registries, repositories, and background monitors MUST be constructed and wired inside `AppGraph` on `OopbotApplication` (including the single `OopbotDatabase` instance shared across `Preferences`, `NoticeStore`, `SessionRepository`, `ChatViews`, and `ChatInbox`). Avoid ad-hoc mutable singletons outside `AppGraph`.
- **Main-Thread Scope Discipline:** `AppGraph.scope` uses `SupervisorJob() + Dispatchers.Main.immediate`. Blocking disk/SQLite/network/JNI work inside `data/`, `host/`, or `syntax/` must switch to `Dispatchers.IO`, `OopbotDatabase.writer`, or `Dispatchers.Default` cleanly.
- **Process Keep-Alive & Lease Invariants:** `AppGraph.holdWhileWorking()` coordinates `KeepAlive`'s two power-tier holds (`Active` for busy chats, post-turn grace, or terminal commands; `Standby` with zero wake lock for waiting background tasks or opt-in `preferences.backgroundStandby`) and recovers failed background starts via `KeepAlive.sync()` on foreground return (`ProcessLifecycleOwner.onStart`) and boot (`StandbyBootReceiver`); `AppGraph.endLocalModelLeases()` releases local model reservations as soon as a chat turn finishes.
- **Data Security (`data/`):** Encrypted/protected credentials (`RemotePasswords.kt`) and user notices (`NoticeStore.kt` / `session_notices`) must remain isolated in app-private storage; never log API keys or SSH passwords.
- **Termux Version Lockstep & Internet CLI Bundle (`termux/`):** `TermuxSetup.DEFAULT_OOPBOT_VERSION` MUST always match root `Cargo.toml` `version`. `TermuxSetup.fdroidCommand` (and `android/host/src/helper/oopbot-setup.sh`) installs required `curl` plus best-effort internet CLI packages (`aria2`, `wget`, `jq`, `dnsutils`, `netcat-openbsd`, `openssh`, `git`), prefers multi-connection `aria2c` with `curl` fallback for GitHub Release downloads, and keeps `inBash` free of `'`, `\`, and `\n`.

## Work Guidance
- Business state and repositories belong in `core/`, `agent/`, `schedule/`, `data/`, `host/`, `localmodel/`, or `workspace/`—never inside `@Composable` UI files under `ui/`.
- Unit tests mirror the exact package path under `android/app/src/test/kotlin/io/jeph/oopbot/...`.

## Verification
- `cd android && python3 scripts/check-layering.py`
- `cd android && gradle :app:ktlintCheck :app:detektDebug :app:detektDebugUnitTest :app:testDebugUnitTest --no-daemon --stacktrace --continue`

## Child graph Index
- [core/AGENTS.md](core/AGENTS.md) — Layer 0 shared value models, narrow contracts (`FolderDisplay`, `ScheduleProposalHandler`), and platform primitives (`AppStrings`, `KeepAliveHandle`).
- [agent/AGENTS.md](agent/AGENTS.md) — Chat agent processes, `AgentService`, RPC client, timeline models, inbox, and notifications.
- [schedule/AGENTS.md](schedule/AGENTS.md) — Persistent scheduled agent jobs (`CronExpression`, `AlarmScheduler`, `ScheduleAlarmReceiver`, `ScheduleRunner`).
- [data/AGENTS.md](data/AGENTS.md) — `OopbotDatabase` (SQLite WAL + FTS4), preferences/notice migration, session index, transcript cache, drafts, inbox, and schedule stores.
- [host/AGENTS.md](host/AGENTS.md) — `HostServer`, `HostClient`, `SessionHost`, `OopbotBridge` JNI, Termux/SSH transport, and file/git RPC hosts.
- [localmodel/AGENTS.md](localmodel/AGENTS.md) — Local LLM catalog, `:inference` AIDL process, LiteRT-LM & llama.cpp engines, and lease scheduler.
- [workspace/AGENTS.md](workspace/AGENTS.md) — Multi-pane layout, open tabs, file/commit tab registries, and interactive terminal sessions.
- [ui/AGENTS.md](ui/AGENTS.md) — Jetpack Compose screens, navigation, shared components, theme tokens, and draw/recomposition rules.
