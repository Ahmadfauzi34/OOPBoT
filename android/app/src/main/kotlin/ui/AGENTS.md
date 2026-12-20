# Jetpack Compose UI, Navigation & Design System (`app.oopbot.ui`)

## Purpose
Contains the entire Jetpack Compose presentation layer, app navigation, theme tokens, shared UI primitives, and feature-specific screens/panes.

## Ownership & Feature Placement Rules
Place every UI file strictly in its matching feature folder:
- **Shell & Root Navigation:** `UiGraph.kt` (`ChatViews`, `ExplorerTrees`, `GitWorkspaces`), `MainScreen.kt`, `AppNavigator.kt`, `PaneRow.kt`, `WorkspacePane.kt`, `ShellActions.kt`, `StackTransition.kt`, `ChatInboxPill.kt`.
- **Chat & Conversation View (`ui/chat/`):** Message stream, input composer, slash commands, model picker sheet, extension widgets/tabs, tool cards, approval cards (`ExtensionUiCard`, `ScheduleProposalCard`), export sheets.
- **Shared Design Primitives (`ui/components/`):** Cross-feature reusable composables (`Primitives.kt`, `ScrollFades.kt`, `SearchField.kt`, `SelectionCircle.kt`, `SimmeringPot.kt`, `SnackbarStack.kt`, `SwipeAway.kt`, Markdown/code highlighting blocks).
- **Files & Markdown Preview (`ui/files/`):** File explorer, source code viewer (`FileScreen.kt`), Markdown preview. The Files tree browses an allowlisted root (`FilesRootKind.Workspace` or Termux `Home`, never a client-sent home path; home is not offered for a remote workspace), each root keeping its own tree state; long-press opens the entry context menu (new folder/file in context, rename, select, cut/copy/paste, move to trash, copy path, properties); rename and create refuse overwrite, and renaming a link is refused by the engine. Multi-select checks entries for batch trash/cut/copy; delete goes to the root's trash (restore or permanent delete, both confirmed, from the Trash panel), never straight to permanent; cut/copy paste stays within one root and refuses overwrite.
- **Git Diff & Commit Viewer (`ui/git/`):** Changes pane, commit viewer, diff renderer (`DiffDocument.kt`, `DiffView.kt`), git workspace.
- **Settings & Configuration (`ui/settings/`):** Provider/model editors, remote host forms, backups, local models, subscriptions, theme picker.
- **Schedules (`ui/schedules/`):** Scheduled agent list (`SchedulesScreen`, `ExactTimingSection`, `ExactAlarmStatus`), create/edit form (`ScheduleEditorScreen`, `ScheduleDraft`), human-readable formatting (`ScheduleFormat`), and run history + chat deep-links (`ScheduleRunsScreen`, `resolveRunChatLocation`). Toggle/save/delete mutations execute on `AppGraph.scope` (`Dispatchers.IO`) with `OopbotSqlException` handling so navigating away never cancels persistence; `ExactTimingSection` remains visible even when the job list is empty; `ScheduleDraft` clears `sessionPath` if `cwd` moves away from `sessionCwd`; `ScheduleRunsScreen` opens historical runs using persisted `run.cwd` (with session-index and `job.cwd` fallback); `SchedulesLinkRow` uses `rememberMinuteClockMillis()`; and `ScheduleFormat` appends non-local Cron timezones.
- **Workspace Sidebar & Folder Picker (`ui/sidebar/`):** `Sidebar.kt`, `WorkspaceRow.kt`, folder browser/search, machine selector.
- **Other Features:** `ui/archive/`, `ui/auth/`, `ui/onboarding/`, `ui/remote/`, `ui/subagents/`, `ui/terminal/`, `ui/workspace/`.
- **Design Tokens (`ui/theme/`):** `AppTheme.kt`, `OopbotTheme.kt`, `OopbotColors.kt`, `OopbotTokens.kt`, `OopbotFonts.kt`, `LauncherIcon.kt`.

## Local Contracts
- **Strict UI / Business Separation:** Composables under `ui/` MUST NOT manage sockets, file I/O, or RPC transport directly; delegate actions and observe state from `app/AppGraph` (`agent/`, `host/`, `data/`, `workspace/`) and `ui/UiGraph`. Non-UI packages MUST NEVER import `ui/*`, `ui/` MUST NEVER import `(root)`, and `ui/components/` + `ui/theme/` MUST remain pure design-system packages free of feature screen or domain imports (enforced by `android/scripts/check-layering.py`).
- **Compose Draw & Allocation Performance:**
  - Prefer `Modifier.drawWithCache` over `drawBehind` / `drawWithContent` whenever creating `Brush`, gradient shaders, `Path`, or `Paint` objects per frame.
  - Reuse `Path` buffers via `Path.rewind()` instead of `reset()` on animated shapes (`SimmeringPot.kt`).
  - Cache `Stroke`, `TextStyle`, `NumberFormat`, and style allocations across recompositions with `remember(...)`; keep UI parse/highlight/split/thumbnail caches (`MarkdownCache`, `HighlightCache`, `SourceLinesCache`, `ThumbnailCache`) bounded by entry and memory/char budgets.
  - Avoid subcomposition (`BoxWithConstraints`) inside scrolling Markdown items (`MarkdownTable.kt` uses `Modifier.layout` + `TableWidthsCache`) and full-pane wrappers (`ChangesPane.kt` uses `Modifier.onSizeChanged`).
  - Pause infinite animations inside side panels composed off-screen (`MainScreen.kt` provides `LocalPotsSimmer` to `Sidebar` and `LocalSpinnersAnimate` to `PaneExplorer`, and `ChangesPane.kt` suppresses the toolbar spinner during initial full-pane loading).
  - Keep swipe-to-remove row chrome (`SwipeAway.kt`) pre-composed for swipeable rows so drag frames run in layer/draw phases without per-frame or pixel-1 recomposition.
  - Wrap `stackTransition` destinations in `TransitionFrame` (`StackTransition.kt`) and defer non-critical refreshes and heavy stream/asset mounts until `LocalTransitionSettled.current` settles; keep `PackageManager` and `AssetManager` reads off the main thread.
  - Keep `SelectionContainer` opt-in on large virtualized code lists (`FileScreen.kt`) and disabled while an assistant message is actively streaming (`OopbotMarkdown.kt`).
  - Provide stable `key` and `contentType` lambdas on `LazyColumn` / `LazyRow` item lists (`FileScreen.kt`, `CommitsSection.kt`, timelines, diffs, logs); avoid `IntrinsicSize.Min` + per-row `Canvas` in `LazyColumn` rows (`CommitsSection.kt` draws the commit rail in `Modifier.drawWithCache`).
  - Annotate immutable UI state/model classes wrapping lists, sealed trees, or row styling with `@Immutable` (`DiffDocument.kt`, `DiffView.kt` `DiffRowStyle`, `TimelineModels.kt`), and run `DiffView.kt` Tree-Sitter highlighting lazily for visible + ±1 neighbor expanded files via `HighlightCache.shared` with a per-side char cap (`MAX_DIFF_HIGHLIGHT_CHARS`).
- **Offline Cache & Persistent UI State (`ui/chat/`, `ui/files/`, `ui/git/`, `ui/subagents/`, `ui/archive/`):**
  - `UiGraph.chatViews` (`ChatViews`) hydrates and persists per-session drafts, subagent steer drafts, stream scroll position, and expanded folds to SQLite `chat_drafts`; debounce text draft saves and flush on disposal / scroll settle. Read-only `ArchivedChatScreen` and `SubagentScreen` views leave `ChatView.onSave == null`.
  - `UiGraph.explorerTrees` (`ExplorerTrees`) and `UiGraph.gitWorkspaces` (`GitWorkspaces`) own Explorer file trees and git workspace state across navigation and configuration changes, hydrating/persisting snapshots via `ExplorerCache` on `Dispatchers.IO` (never overwriting live results) and applying a 3s cooldown on automatic drawer-open refreshes while keeping explicit Refresh forced.
  - `SubagentScreen` fetches transcripts with `preferCache = !live` so running subagents poll Termux directly while finished runs use cached transcripts & offline fallback.
  - `ArchiveScreen` combines instant metadata matching with debounced FTS4 `SessionRepository.searchMessages` content queries.
- **Localization & Pseudolocale Compliance:** Zero hardcoded user-facing strings in Kotlin; add all UI copy to `android/app/src/main/res/values/strings_*.xml` matching the domain file (`strings_chat.xml`, `strings_settings.xml`, etc.).
- **Shared Theme & Primitives:** Consume colors, spacing, and typography exclusively from `ui/theme/` (`OopbotTheme`, `OopbotColors`, `OopbotTokens`, `OopbotFonts`) instead of raw hex literals or ad-hoc wrappers.
- **Composer strip native tabs & the Changes list (`ui/chat/`):** The Subagents and Changes tabs are native tabs in the composer strip (`WidgetTabStrip`, `WidgetTabRow`), not extension widgets: they are built in Kotlin from chat state, while extension widgets arrive from the engine as `ExtensionWidget` lines. The strip's tabs ride in one holder, `ComposerTabs` (`Composer.kt`), because detekt caps a composable at 8 parameters and each native tab would add one. The Changes list itself is a pure derivation, `editedFiles` (`EditedFile.kt`), over the timeline: a finished edit/write call whose terminal result arrived. That arrival is proven by `ToolCall.hadResult` (`agent/`): only `finished`/`withResult` sets it, `replaceMessage` preserves it across message rebuilds, `settle()` never sets it. In the Changes sheet tapping an edited file's name or its chevron expands that edit's diff in place (capped at 300 shown lines, the rest counted in a note) and collapses it again; tapping the +added/-removed figure or long-pressing the row opens the tool call, and a file without a diff opens it on tap. The chevron is a 48dp target with the icon centered and carries an expanded/collapsed `stateDescription`. `WidgetTabRow` must be called exactly once, unconditionally, inside the same `AnimatedVisibility` content as its strip: its `rememberLazyListState()` and the per-tab `remember { rising(...) }` get their slot identity there, and a second call site (or a conditional one) would silently reset the row's scroll and rise state.

## Work Guidance
- Promote a widget to `ui/components/` only when reused across 2+ features; keep single-feature UI inside its `ui/<feature>/` folder.
- Mirror pure UI helper/state unit tests under `android/app/src/test/kotlin/ui/<feature>/`.

## Verification
- `cd android && gradle :app:ktlintCheck :app:detektDebug :app:testDebugUnitTest --tests "app.oopbot.ui.*"`
- Optional stability audit: `cd android && gradle -Poopbot.composeReports=true :app:compileReleaseKotlin`

## Child graph Index
- None (leaf domain covering all `ui/*` subpackages).
