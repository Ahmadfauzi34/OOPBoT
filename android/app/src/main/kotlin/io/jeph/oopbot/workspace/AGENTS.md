# Android Workspace Panes, Tabs & Sessions (`io.jeph.oopbot.workspace`)

## Purpose
Manages multi-pane workspace state (`Panes`), open non-chat tabs (`OpenTabs`, `FileTabs`, `CommitTabs`, `TerminalRegistry`, `TerminalSession`), and workspace layout persistence orchestration (`WorkspaceLayout`).

## Ownership
- **Pane & Tab State:** `Panes.kt` (`Panes`, `PaneItem`, `WorkspaceTab`), `OpenTabs.kt`, `WorkspaceLayout.kt`.
- **Feature Tab Registries & Sessions:** `FileTabs.kt` (`FileTab`, `FileTabRegistry`, `FileState`), `CommitTabs.kt` (`CommitTab`, `CommitTabRegistry`, `CommitDiffState`), `TerminalRegistry.kt`, `TerminalSession.kt` (`TerminalState`).

## Local Contracts
- **Consolidated Workspace Home:** All non-chat tab controllers (`FileTabRegistry`, `CommitTabRegistry`, `TerminalRegistry`) live alongside `Panes` and `OpenTabs` in `workspace/` (no standalone `files/`, `git/`, or `terminal/` top-level packages), eliminating `files <-> workspace`, `git <-> workspace`, and `terminal <-> workspace` mutual cycles.
- **Shared Value Models in Layer 0:** Pure workspace models (`Pane`, `SavedLayout`, `SavedTab`, `SavedPaneItem`) and path helpers (`folderKey`, `sameFolder`) live in `core/model/` so `agent/`, `data/`, and `ui/` depend on `core/model/` rather than creating cycles back into `workspace/`.
- **Strict Non-UI Boundary:** Files in `workspace/` MUST NOT import `ui/*` packages (enforced by `android/scripts/check-layering.py`).

## Work Guidance
- Keep Compose tab rows, sheets, and terminal/file/commit screens in `ui/workspace/`, `ui/files/`, `ui/git/`, and `ui/terminal/`.
- Guard pane history, tab pruning, and layout serialization changes with unit tests in `android/app/src/test/kotlin/io/jeph/oopbot/workspace/`.

## Verification
- `python3 android/scripts/check-layering.py`
- `cd android && gradle :app:testDebugUnitTest --tests "io.jeph.oopbot.workspace.*"`

## Child graph Index
- None (leaf domain coordinating `core/model/` and `host/` [`FileHost`, `GitHost`, `HostClient`]).
