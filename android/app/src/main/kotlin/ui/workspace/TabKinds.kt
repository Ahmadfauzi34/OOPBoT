package app.oopbot.ui.workspace

import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import app.oopbot.R
import app.oopbot.ui.files.FileActionsSheet
import app.oopbot.ui.files.FileScreen
import app.oopbot.ui.git.CommitActionsSheet
import app.oopbot.ui.git.CommitScreen
import app.oopbot.ui.terminal.TerminalActionsSheet
import app.oopbot.ui.terminal.TerminalScreen
import app.oopbot.workspace.WorkspaceTab

// What the UI does differently for each kind of tab. Everything else, from the tab menu's list and count to swapping,
// Back and closing, works on any WorkspaceTab, so a new kind only adds a branch to each `when` here.

/** Where [this] lists in the tab menu: terminals first, then files, then commits, each oldest first. */
internal val WorkspaceTab.menuGroup: Int
  get() = when (this) {
    is WorkspaceTab.Terminal -> 0
    is WorkspaceTab.File -> 1
    is WorkspaceTab.Commit -> 2
  }

/** What closing a tab from the tab menu asks first: an icon, a title, a text and the confirm button's label. */
internal class CloseWarning(
  @DrawableRes val icon: Int,
  @StringRes val title: Int,
  @StringRes val text: Int,
  @StringRes val confirm: Int,
  /** The one format argument of [text], such as a file's name, when it takes one. */
  val textArg: String? = null,
)

/** What closing [this] from the tab menu asks first, or null when it closes without asking. */
internal fun WorkspaceTab.closeWarning(): CloseWarning? = when (this) {
  is WorkspaceTab.Terminal -> CloseWarning(
    icon = R.drawable.ic_lucide_square_terminal,
    title = R.string.terminal_close_confirm_title,
    text = R.string.terminal_close_confirm_text,
    confirm = R.string.terminal_close_confirm,
  ).takeIf { session.mayHaveWorkRunning() }

  // A dirty draft is lost by closing, so every close path asks first, as the file's own Close does.
  is WorkspaceTab.File -> CloseWarning(
    icon = R.drawable.ic_lucide_file_text,
    title = R.string.file_discard_title,
    text = R.string.file_discard_note,
    confirm = R.string.file_discard,
    textArg = file.name,
  ).takeIf { file.dirty }

  is WorkspaceTab.Commit -> null
}

/** [tab]'s screen in a pane. */
@Composable
internal fun WorkspaceTabScreen(tab: WorkspaceTab, controls: PaneControls) {
  when (tab) {
    is WorkspaceTab.Terminal -> TerminalScreen(tab.session, controls)
    is WorkspaceTab.File -> FileScreen(tab.file, controls)
    is WorkspaceTab.Commit -> CommitScreen(tab.commit, controls)
  }
}

/** [tab]'s row in the tab menu, highlighted while it's [current]. */
@Composable
internal fun WorkspaceTabRow(tab: WorkspaceTab, current: Boolean, onOpen: () -> Unit, onActions: () -> Unit) {
  when (tab) {
    is WorkspaceTab.Terminal -> TerminalTabRow(tab.session, current, onOpen, onActions)
    is WorkspaceTab.File -> FileTabRow(tab.file, current, onOpen, onActions)
    is WorkspaceTab.Commit -> CommitTabRow(tab.commit, current, onOpen, onActions)
  }
}

/** [tab]'s actions sheet in the tab menu, where [onClose] closes it. */
@Composable
internal fun WorkspaceTabActionsSheet(tab: WorkspaceTab, onClose: () -> Unit, onDismiss: () -> Unit) {
  when (tab) {
    is WorkspaceTab.Terminal -> TerminalActionsSheet(session = tab.session, onClose = onClose, onDismiss = onDismiss)
    is WorkspaceTab.File -> FileActionsSheet(file = tab.file, onClose = onClose, onDismiss = onDismiss)
    is WorkspaceTab.Commit -> CommitActionsSheet(onClose = onClose, onDismiss = onDismiss)
  }
}
