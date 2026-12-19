package app.oopbot.ui

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.EnterExitState
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.togetherWith
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.lifecycle.compose.LifecycleStartEffect
import app.oopbot.agent.AgentProcess
import app.oopbot.app.appGraph
import app.oopbot.core.model.Pane
import app.oopbot.host.FilesRootKind
import app.oopbot.ui.chat.ChatScreen
import app.oopbot.ui.chat.ChatViews
import app.oopbot.ui.chat.rememberPaneChats
import app.oopbot.ui.components.SnackbarStackState
import app.oopbot.ui.files.ExplorerPanel
import app.oopbot.ui.files.ExplorerSelection
import app.oopbot.ui.workspace.PaneControls
import app.oopbot.ui.workspace.WorkspaceTabScreen
import app.oopbot.workspace.PaneItem
import app.oopbot.workspace.Panes
import app.oopbot.workspace.TerminalSession
import app.oopbot.workspace.WorkspaceTab
import app.oopbot.workspace.sameAs

/**
 * One pane's screen for what it shows: a chat, a terminal, a file or a commit, or a placeholder for nothing yet. The
 * pane stacks its screens as its history does: what opens over the shown item slides in from the right, and what
 * leaves for an item Back returns to, or for the one replacing a closed tab or an archived chat, slides back out over
 * it. While [covered] by a side panel, whose own slide brings the pane back, the screen changes in place.
 */
@Composable
internal fun WorkspacePane(
  item: PaneItem<AgentProcess>?,
  isCovered: () -> Boolean,
  actions: ShellActions,
  views: ChatViews,
  controls: PaneControls,
  onOpenSettings: () -> Unit,
  onOpenProviders: () -> Unit,
  onOpenOnboarding: () -> Unit,
) {
  val panes = LocalContext.current.appGraph.panes
  val stack = remember(panes, controls.pane) { PaneStack(panes, controls.pane, item) }
  val screen = stack.screenFor(item)
  val paneChats = rememberPaneChats()
  AnimatedContent(
    targetState = screen,
    transitionSpec = {
      val (from, to) = initialState.depth to targetState.depth
      if (isCovered() || from == to) {
        (EnterTransition.None togetherWith ExitTransition.None).apply { targetContentZIndex = to.toFloat() }
      } else {
        stackTransition(from, to)
      }
    },
    contentKey = { it.item },
    label = "pane",
  ) { shown ->
    val leavingControls = remember(controls) { controls.forLeavingScreen() }
    val screenControls = if (transition.targetState == EnterExitState.Visible) controls else leavingControls
    TransitionFrame {
      when (val shownItem = shown.item) {
        is PaneItem.Tab -> WorkspaceTabScreen(shownItem.tab, screenControls)

        is PaneItem.Chat, null -> ChatScreen(
          shownItem?.process,
          paneChats,
          actions,
          views,
          screenControls,
          onOpenSettings,
          onOpenProviders,
          onOpenOnboarding,
        )
      }
    }
  }
}

/** An item a pane shows, at its [depth] in the pane's stack of screens. */
private data class PaneScreen(val item: PaneItem<AgentProcess>?, val depth: Int)

/**
 * [pane]'s stack depth as its item changes: one deeper for an item opened over the one the pane's history now keeps,
 * one shallower for any other, as Back, a closed tab or an archived chat; the same for the same chat reloaded, and to
 * or from nothing shown.
 */
private class PaneStack(private val panes: Panes<AgentProcess>, private val pane: Pane, item: PaneItem<AgentProcess>?) {
  private var shown = PaneScreen(item, depth = 0)

  fun screenFor(item: PaneItem<AgentProcess>?): PaneScreen {
    val previous = shown.item
    if (item == previous) return shown
    // Read rather than observed: the call that changed the item changed the history with it, before the pane
    // recomposed, so it says where the item came from.
    val history = panes.history.value[pane].orEmpty()
    val depth = when {
      previous == null || item == null || item.sameAs(previous) -> shown.depth
      previous in history -> shown.depth + 1
      else -> shown.depth - 1
    }
    shown = PaneScreen(item, depth)
    return shown
  }
}

/**
 * Tells the dialog notifications and the chat inbox which [chats] the user sees: those shown in a pane with no side
 * panel over them, while OOPBoT is on screen and no other screen covers the panes.
 */
@Composable
internal fun ChatsOnScreen(chats: Set<AgentProcess>) {
  val chatsOnScreen = LocalContext.current.appGraph.chatsOnScreen
  LifecycleStartEffect(chats) {
    chatsOnScreen.value = chats
    onStopOrDispose { chatsOnScreen.value = emptySet() }
  }
}

/**
 * [pane]'s explorer, for the folder of [item], what the pane shows. Opening a file or a commit shows it in the pane
 * and slides back to it, as Paseo's compact explorer does; the shown file's row is highlighted. One the other pane
 * shows stays there, and [onSwapPanes] brings that pane to this side.
 */
@Composable
internal fun PaneExplorer(
  pane: Pane,
  item: PaneItem<AgentProcess>?,
  isOpen: () -> Boolean,
  snackbar: SnackbarStackState,
  onSwapPanes: () -> Unit,
  onClose: () -> Unit,
) {
  val graph = LocalContext.current.appGraph
  val cwd = item?.cwd
  val shownFile = ((item as? PaneItem.Tab)?.tab as? WorkspaceTab.File)?.file
  val closeOrSwap = { opened: Boolean ->
    if (!opened) onSwapPanes()
    onClose()
  }
  ExplorerPanel(
    cwd = cwd,
    isOpen = isOpen,
    selected = ExplorerSelection(shownFile?.path, shownFile?.kind ?: FilesRootKind.Workspace),
    snackbar = snackbar,
    onClose = onClose,
    onOpenFile = { kind, path -> cwd?.let { closeOrSwap(graph.files.open(pane, it, path, kind)) } },
    onOpenCommit = { commit -> cwd?.let { closeOrSwap(graph.commits.open(pane, it, commit)) } },
  )
}

/**
 * Removing a focused terminal view hands focus to the first text field, a chat's composer, raising the keyboard; so
 * focus is cleared whenever a terminal leaves a pane.
 */
@Composable
internal fun ClearFocusWhenTerminalLeaves(terminals: Set<TerminalSession>) {
  val focus = LocalFocusManager.current
  var previous by remember { mutableStateOf(emptySet<TerminalSession>()) }
  LaunchedEffect(terminals) {
    if (!terminals.containsAll(previous)) focus.clearFocus()
    previous = terminals
  }
}
