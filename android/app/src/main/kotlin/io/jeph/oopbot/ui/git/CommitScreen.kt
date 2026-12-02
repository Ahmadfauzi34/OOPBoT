package io.jeph.oopbot.ui.git

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.jeph.oopbot.R
import io.jeph.oopbot.agent.AgentProcess
import io.jeph.oopbot.app.appGraph
import io.jeph.oopbot.host.GitDiff
import io.jeph.oopbot.ui.components.OopbotSheet
import io.jeph.oopbot.ui.components.SheetRow
import io.jeph.oopbot.ui.remote.AutoReconnect
import io.jeph.oopbot.ui.remote.RemoteConnectDialogs
import io.jeph.oopbot.ui.remote.rememberRemoteConnector
import io.jeph.oopbot.ui.sidebar.rememberFolderNames
import io.jeph.oopbot.ui.theme.OopbotTokens
import io.jeph.oopbot.ui.theme.oopbotColors
import io.jeph.oopbot.ui.workspace.PaneControls
import io.jeph.oopbot.ui.workspace.PaneHeader
import io.jeph.oopbot.ui.workspace.PublishTabActions
import io.jeph.oopbot.ui.workspace.TabAction
import io.jeph.oopbot.workspace.CommitDiffState
import io.jeph.oopbot.workspace.CommitTab
import io.jeph.oopbot.workspace.WorkspaceTab
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * One open commit in a pane: the pane's header with the commit's title and the commit's actions, which acts through
 * [controls], then just what the commit changed, every file unfolded, as the Changes tab draws a diff. It follows the
 * global Wrap lines and Hide whitespace settings; hiding whitespace reads the commit again with git's `-w`. A commit
 * never changes, so it's read once per whitespace setting.
 */
@Composable
internal fun CommitScreen(commit: CommitTab, controls: PaneControls, modifier: Modifier = Modifier) {
  val graph = LocalContext.current.appGraph
  val state by commit.state.collectAsStateWithLifecycle()
  val hideWhitespace by graph.preferences.diffHideWhitespace.collectAsStateWithLifecycle()
  val wrapLines by graph.preferences.diffWrapLines.collectAsStateWithLifecycle()
  PublishTabActions(
    controls.shownTab,
    listOf(
      TabAction(R.string.git_commit_close, R.drawable.ic_lucide_x, {
        controls.onCloseTab(WorkspaceTab.Commit(commit))
      }, destructive = true),
    ),
  )
  // A fresh list per commit, so switching commits never carries the old one's scroll position over.
  val list = remember(commit) { LazyListState() }
  LaunchedEffect(commit, hideWhitespace) { commit.load(hideWhitespace) }
  val scope = rememberCoroutineScope()
  val connector = rememberRemoteConnector()
  RemoteConnectDialogs(connector)
  val host = rememberFolderNames().remote(commit.cwd)?.host
  val remoteHosts = LocalContext.current.appGraph.remoteHosts
  val unreachable = (state as? CommitDiffState.Failed)?.remote
  // A read that found the connection gone shows the host disconnected in the sidebar and chat banner too.
  LaunchedEffect(host?.id, unreachable) {
    if (host != null && unreachable != null) remoteHosts.noteFailure(host.id, unreachable.code)
  }
  // A failed read is read again once the host is connected.
  val reload = { scope.launch { commit.load(hideWhitespace) } }
  val connect = host?.let { shown -> { connector.connect(shown.id, shown.name) { reload() } } }
  if (host != null) AutoReconnect(connector, host, unreachable?.code) { reload() }

  Column(modifier = modifier.fillMaxSize().background(oopbotColors.surface0)) {
    PaneHeader(title = commit.title, cwd = commit.cwd, controls = controls)
    CommitBody(commit.id, state, wrapLines, list, connect, Modifier.weight(1f))
  }
}

/** What the commit changed, or a note in its place; an error only connecting the remote host fixes offers [onConnect]. */
@Composable
private fun CommitBody(
  commitKey: Int,
  state: CommitDiffState,
  wrapLines: Boolean,
  list: LazyListState,
  onConnect: (() -> Unit)?,
  modifier: Modifier,
) {
  when (state) {
    CommitDiffState.Loading -> DiffNote(text = null, modifier = modifier, loading = true)

    CommitDiffState.NotFound -> DiffNote(stringResource(R.string.git_commit_not_found), modifier)

    is CommitDiffState.Failed -> DiffNote(
      state.message.ifEmpty { stringResource(R.string.git_refresh_failed) },
      modifier,
      onConnect = onConnect?.takeIf { state.remote?.needsConnect == true },
    )

    is CommitDiffState.Loaded -> CommitDiffContent(commitKey, state.diff, wrapLines, list, modifier)
  }
}

@Composable
private fun CommitDiffContent(
  commitKey: Int,
  diff: GitDiff,
  wrapLines: Boolean,
  list: LazyListState,
  modifier: Modifier,
) {
  var document by remember(commitKey) { mutableStateOf<DiffDocument?>(null) }
  LaunchedEffect(commitKey, diff) {
    val previous = document
    document = withContext(Dispatchers.Default) { DiffDocument.build(diff, previous) }
  }
  val shown = document
  when {
    shown == null -> DiffNote(text = null, modifier = modifier, loading = true)

    shown.tooLarge -> DiffTooLarge(modifier)

    shown.sections.isEmpty() -> DiffNote(stringResource(R.string.git_empty), modifier)

    else -> DiffView(
      document = shown,
      wrapLines = wrapLines,
      collapsed = emptySet(),
      onToggle = null,
      state = list,
      modifier = modifier,
      contentPadding = PaddingValues(
        bottom = OopbotTokens.Spacing.s16 + WindowInsets.navigationBars.asPaddingValues().calculateBottomPadding(),
      ),
    )
  }
}

/** A commit tab's actions: close it. */
@Composable
internal fun CommitActionsSheet(onClose: () -> Unit, onDismiss: () -> Unit) {
  OopbotSheet(onDismissRequest = onDismiss) { dismiss ->
    SheetRow(
      label = stringResource(R.string.git_commit_close),
      icon = R.drawable.ic_lucide_x,
      labelColor = oopbotColors.destructive,
      onClick = { dismiss(onClose) },
    )
  }
}
