# Android Kotlin Application (`android/app/src/main/kotlin/`, package `app.oopbot`)

## Purpose
Root Kotlin package for the Android OOPBoT application: dependency graph (`AppGraph`), application lifecycle (`OopbotApplication`), activities (`MainActivity`, `LauncherActivity`), and feature packages.

## Ownership & Package Map
Every feature has a strict home in a **0-cycle topological DAG** (verified by `android/scripts/check-layering.py`):
- **Layer 8 — App Entry (`(root)`):** `OopbotApplication.kt` (creates and attaches `AppGraph`, `UiGraph`, `AgentRuntimeHost`, `TermuxWakeHost`, `ScheduleRuntimeHost`), `LauncherActivity.kt`, `MainActivity.kt`.
- **Layer 7 — Compose UI, Theme & Components (`ui/`):** See [ui/AGENTS.md](ui/AGENTS.md) (includes `UiGraph.kt` for long-lived Compose state holders).
- **Layer 6 — Headless DI Container (`app/`):** See [app/AGENTS.md](app/AGENTS.md) (`AppGraph.kt`, `Context.appGraph`).
- **Layer 5 — Feature Orchestration (`localmodel/`, `schedule/`, `workspace/`):** See [localmodel/AGENTS.md](localmodel/AGENTS.md), [schedule/AGENTS.md](schedule/AGENTS.md), and [workspace/AGENTS.md](workspace/AGENTS.md).
- **Layer 4 — Agent Runtime & Timeline (`agent/`):** See [agent/AGENTS.md](agent/AGENTS.md).
- **Layer 3 — Persistent State & Repositories (`data/`):** See [data/AGENTS.md](data/AGENTS.md).
- **Layer 2 — Termux & Remote Host Transport (`host/`):** See [host/AGENTS.md](host/AGENTS.md) (includes `TermuxIdentity.kt` and `TermuxWakeHost.kt`).
- **Layer 1 — Termux Installation & Setup Scripts (`termux/`):** `TermuxSetup.kt` (`DEFAULT_OOPBOT_VERSION`), `TermuxInstall.kt`.
- **Layer 0 — Zero-Dependency Leaves (`core/`, `syntax/`):** See [core/AGENTS.md](core/AGENTS.md); Tree-Sitter highlighting wrapper (`syntax/`: `TreeSitter.kt`, `Grammar.kt`, `Captures.kt`).

## Local Contracts
- **Strict 0-Cycle DAG (`android/scripts/check-layering.py`):** `core/` MUST remain a zero-dependency leaf; non-UI packages (including `app/`) MUST NEVER import `ui/*`; `ui/components/` and `ui/theme/` MUST remain pure design-system packages; NO package may import `(root)` symbols; and the top-level package graph MUST remain a **0-cycle DAG** (0 mutual cycles and 0 multi-node SCCs via Tarjan SCC check, with `android/scripts/layering-baseline.json` empty).
- **Centralized AppGraph & UiGraph DI:** Long-lived headless registries, repositories, and background monitors MUST be wired inside `app/AppGraph` (with `ui/UiGraph` holding Compose-coupled caches like `ChatViews`, `ExplorerTrees`, and `GitWorkspaces`), instantiated once by `OopbotApplication`. Avoid ad-hoc mutable singletons outside `AppGraph`/`UiGraph`.
- **Main-Thread Scope Discipline:** `AppGraph.scope` uses `SupervisorJob() + Dispatchers.Main.immediate`. Blocking disk/SQLite/network/JNI work inside `data/`, `host/`, or `syntax/` must switch to `Dispatchers.IO`, `OopbotDatabase.writer`, or `Dispatchers.Default` cleanly.
- **Process Keep-Alive & Lease Invariants:** `AppGraph.holdWhileWorking()` coordinates `KeepAlive`'s two power-tier holds (`Active` for busy chats, post-turn grace, or terminal commands; `Standby` with zero wake lock for waiting background tasks or opt-in `preferences.backgroundStandby`) and recovers failed background starts via `KeepAlive.sync()` on foreground return (`ProcessLifecycleOwner.onStart`) and boot (`StandbyBootReceiver`); `AppGraph.endLocalModelLeases()` releases local model reservations as soon as a chat turn finishes.
- **Data Security (`data/`):** Encrypted/protected credentials (`RemotePasswords.kt`) and user notices (`NoticeStore.kt` / `session_notices`) must remain isolated in app-private storage; never log API keys or SSH passwords.
- **Termux Version Lockstep & CLI Bundle (`termux/`):** `TermuxSetup.DEFAULT_OOPBOT_VERSION` MUST always match root `Cargo.toml` `version`. `TermuxSetup.fdroidCommand`, `PlaySetup.command`, `HostFailure.upgradeCommand`, and `android/host/src/helper/oopbot-setup.sh` MUST NEVER run global `pkg upgrade` (which forcibly upgrades unrelated user-installed toolchains like `golang`/`rust`); they MUST use `pkg update` and install only missing packages (`curl` + best-effort `aria2`, `wget`, `jq`, `dnsutils`, `netcat-openbsd`, `openssh`, `git`, `ripgrep`), prefer multi-connection `aria2c` with `curl` fallback for GitHub Release downloads, and keep `inBash` free of `'`, `\`, and `\n`.

## Work Guidance
- Business state and repositories belong in `core/`, `termux/`, `host/`, `data/`, `agent/`, `localmodel/`, `schedule/`, `workspace/`, or `app/`—never inside `@Composable` UI files under `ui/`.
- Unit tests mirror the exact flattened subpackage path under `android/app/src/test/kotlin/...` (omitting the `app.oopbot` root directory per official Kotlin source layout, enforced by Detekt `InvalidPackageDeclaration`).

## Verification
- `cd android && python3 scripts/check-layering.py`
- `cd android && gradle :app:ktlintCheck :app:detektDebug :app:detektDebugUnitTest :app:testDebugUnitTest --no-daemon --stacktrace --continue`

## Child graph Index
- [core/AGENTS.md](core/AGENTS.md) — Layer 0 shared value models, narrow contracts (`FolderDisplay`, `ScheduleProposalHandler`, `AgentPoolControl`), and platform primitives (`AppStrings`, `AppEntry`, `KeepAliveHandle`, `TermuxBuild`).
- [app/AGENTS.md](app/AGENTS.md) — Layer 6 headless DI container (`AppGraph`, `Context.appGraph`).
- [agent/AGENTS.md](agent/AGENTS.md) — Chat agent processes, `AgentService`, `AgentRuntimeHost`, RPC client, timeline models, inbox, and notifications.
- [schedule/AGENTS.md](schedule/AGENTS.md) — Persistent scheduled agent jobs (`CronExpression`, `AlarmScheduler`, `ScheduleAlarmReceiver`, `ScheduleRuntimeHost`, `ScheduleRunner`).
- [data/AGENTS.md](data/AGENTS.md) — `OopbotDatabase` (SQLite WAL + FTS4), preferences/notice migration, session index, transcript cache, drafts, inbox, and schedule stores.
- [host/AGENTS.md](host/AGENTS.md) — `HostServer`, `HostClient`, `SessionHost`, `TermuxIdentity`, `TermuxWakeHost`, `OopbotBridge` JNI, Termux/SSH transport, and file/git RPC hosts.
- [localmodel/AGENTS.md](localmodel/AGENTS.md) — Local LLM catalog, `:inference` AIDL process, LiteRT-LM & llama.cpp engines, and lease scheduler.
- [workspace/AGENTS.md](workspace/AGENTS.md) — Multi-pane layout, open tabs, file/commit tab registries, and interactive terminal sessions.
- [ui/AGENTS.md](ui/AGENTS.md) — Jetpack Compose screens, `UiGraph`, navigation, shared components, theme tokens, and draw/recomposition rules.
