# Android Core Layer (`app.oopbot.core`)

## Purpose
Layer 0 neutral foundation for the Android app, mirroring Rust `src/common/`: shared value models, narrow port/contract interfaces, and low-level Android platform helpers with **zero dependencies on feature, storage, transport, or UI packages**.

## Ownership
- **Shared Value Models & Contracts (`core/model/`):** `AppTheme.kt`, `BundledExtension.kt`, `ExplorerModels.kt` (`SortKey`, `ExplorerSort`, `ExplorerTab`), `ExtensionWidget.kt`, `FolderDisplay.kt`, `FolderPaths.kt` (`folderKey`, `sameFolder`), `IdleStop.kt`, `InboxModels.kt` (`ChatLocation`, `InboxReason`, `InboxEntry`), `KeptBySession.kt`, `LocalModelSettings.kt`, `NoticeModels.kt` (`AppNotice`, `NoticeLevel`, `SavedNotice`), `Pane.kt`, `SavedLayout.kt`, `ScheduleModels.kt`, `ScheduleProposalPort.kt`, `ScheduledPromptEnvelope.kt`, `SkillText.kt` (`typedText`).
- **Android Platform Primitives (`core/platform/`):** `AgentPoolControl.kt`, `AppEntry.kt`, `AppStrings.kt`, `KeepAliveHandle.kt`, and variant-specific `TermuxBuild.kt` (`src/debug/.../core/platform/TermuxBuild.kt` & `src/release/.../core/platform/TermuxBuild.kt`).

## Local Contracts
- **Strict Zero-Dependency Leaf (Enforced by `android/scripts/check-layering.py`):** Files under `core/` MUST NEVER import any other `app.oopbot.*` package (except generated `app.oopbot.R` when `@StringRes` / resource helpers are needed). No Compose UI, no `AppGraph`, no `host/`, `data/`, `agent/`, `schedule/`, `localmodel/`, `workspace/`, or `ui/` imports.
- **Keep Contracts Narrow:** Prefer small pure enums, `@Immutable`/value data classes, and `fun interface` / narrow port interfaces (`FolderDisplay`, `KeepAliveHandle`, `AgentPoolControl`, `ScheduleProposalHandler`) so higher layers stay strictly acyclic without leaking implementation details into `core/`.

## Work Guidance
- Promote a type into `core/model/` or `core/platform/` only when shared across 2+ layers or needed to break a reverse dependency / mutual package cycle.
- Keep Compose-only extensions (such as `AppTheme.colors()` in `ui/theme/`) inside `ui/`, leaving `core/model/` free of Compose UI imports (only `androidx.compose.runtime.Immutable` annotations are allowed on shared value models).

## Verification
- Layering gate: `python3 android/scripts/check-layering.py`
- Static & unit checks: `cd android && gradle :app:ktlintCheck :app:detektDebug :app:detektDebugUnitTest :app:testDebugUnitTest --no-daemon --stacktrace --continue`

## Child graph Index
- None (leaf Layer 0 domain covering `core/model/` and `core/platform/`).
