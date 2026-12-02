# Android Application DI Container (`io.jeph.oopbot.app`)

## Purpose
Layer 6 headless composition container (`AppGraph`, `AppGraphOwner`, `Context.appGraph`) wiring Layers 0–5 (`core/`, `termux/`, `host/`, `data/`, `agent/`, `localmodel/`, `schedule/`, `workspace/`) without depending on `ui/` or `(root)`.

## Ownership
- **Headless Dependency Graph:** `AppGraph.kt` (`AppGraph`, `AppGraphOwner`, `Context.appGraph`).

## Local Contracts
- **Strict Zero-UI & Zero-Root Dependency (Enforced by `android/scripts/check-layering.py`):** `app/` MUST NEVER import `io.jeph.oopbot.ui.*` or root `(root)` classes (`OopbotApplication`, `MainActivity`). UI-layer callbacks (`onSessionsDeleted`, `folderDisplay`, `scheduleProposalSummaryFormatter`) are injected from `OopbotApplication`, and Compose state holders (`ChatViews`, `ExplorerTrees`, `GitWorkspaces`) live in `ui/UiGraph.kt`.
- **Single-Owner Lifecycle & Keep-Alive Coordination:** `AppGraph` owns the single `OopbotDatabase`, `KeepAlive`, `AgentRegistry`, `HostClient`, `ScheduleRepository`, `ScheduleRunner`, and coordinates `holdWhileWorking()` and `endLocalModelLeases()`.

## Work Guidance
- Wire new headless repositories/services in `AppGraph` and expose them via `Context.appGraph`; wire Compose-coupled caches/state holders in `ui/UiGraph.kt`.

## Verification
- `python3 android/scripts/check-layering.py`
- `cd android && gradle :app:ktlintCheck :app:detektDebug :app:detektDebugUnitTest :app:testDebugUnitTest --no-daemon --stacktrace --continue`

## Child graph Index
- None (composition layer between domain packages and `ui/`).
