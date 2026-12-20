package app.oopbot.ui.files

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.oopbot.R
import app.oopbot.app.appGraph
import app.oopbot.core.model.ExplorerSort
import app.oopbot.core.model.ExplorerTab
import app.oopbot.core.model.SortKey
import app.oopbot.core.model.folderKey
import app.oopbot.host.FilesRootKind
import app.oopbot.host.GitCommit
import app.oopbot.ui.components.HeaderButton
import app.oopbot.ui.components.LucideIcon
import app.oopbot.ui.components.RoundIconButton
import app.oopbot.ui.components.SnackbarStackState
import app.oopbot.ui.git.ChangesContent
import app.oopbot.ui.git.GitLoss
import app.oopbot.ui.git.GitWorkspace
import app.oopbot.ui.git.TrustPrompt
import app.oopbot.ui.git.shownExplorerTab
import app.oopbot.ui.remote.RemoteConnectDialogs
import app.oopbot.ui.remote.rememberRemoteConnector
import app.oopbot.ui.sidebar.rememberFolderNames
import app.oopbot.ui.theme.OopbotFonts
import app.oopbot.ui.theme.OopbotTokens
import app.oopbot.ui.theme.oopbotColors
import app.oopbot.ui.uiGraph
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * The explorer: a full-width panel beside the workspace with the Changes and Files tabs and a close
 * button. Files has a toolbar to collapse every folder, create a folder at the top of the workspace, show or hide dot
 * files and refresh, and the tree of the workspace folder [cwd]. Folders expand in place, listed as they open; tapping
 * a file calls [onOpenFile] with its workspace-relative path. Each workspace keeps its own expanded folders and scroll
 * position, saved as [ExplorerTrees] says. The tree is listed each time Files comes into view: when the panel [open]s
 * on it and whenever the panel switches to it, by a tap or because Changes went away, since the engine or git may have changed
 * the files meanwhile; failures other than the top folder's show on [snackbar].
 *
 * Changes is there only while the workspace root is a git repository and Termux has git, which is detected when the
 * panel opens or moves to another workspace and on either tab's refresh; nothing polls. The tab last chosen in each
 * workspace is remembered, Changes until one is; while Changes isn't there Files shows without forgetting it. When
 * Changes goes away while the panel is open, [snackbar] says why. Tapping a commit in Changes calls [onOpenCommit].
 */
@Composable
internal fun ExplorerPanel(
  cwd: String?,
  isOpen: () -> Boolean,
  selected: ExplorerSelection,
  snackbar: SnackbarStackState,
  onClose: () -> Unit,
  onOpenFile: (kind: FilesRootKind, path: String) -> Unit,
  onOpenCommit: (GitCommit) -> Unit,
  modifier: Modifier = Modifier,
) {
  val context = LocalContext.current
  val graph = context.appGraph
  val ui = context.uiGraph
  val trees = ui.explorerTrees
  val repositories = ui.gitWorkspaces
  val folder = cwd?.let(::folderKey)
  // A remote workspace's engine home is another machine's, so home is offered only for a local one.
  val remote = folder?.let { rememberFolderNames().isRemote(it) } == true
  var rootKind by remember(folder) { mutableStateOf(FilesRootKind.Workspace) }
  val shownKind = if (remote) FilesRootKind.Workspace else rootKind
  val state = folder?.let { trees[it, shownKind] }
  val repository = folder?.let { repositories[it] }
  val trusted = folder in graph.preferences.trustedRepositories.collectAsStateWithLifecycle().value
  val explorerTabs by graph.preferences.explorerTabs.collectAsStateWithLifecycle()
  val changesAvailable = repository?.detection?.available == true
  val shownTab = shownExplorerTab(explorerTabs[folder], changesAvailable)
  val scope = rememberCoroutineScope()
  val detect = rememberDetection(repository, trusted, snackbar)
  val filesShown = repository == null || shownTab == ExplorerTab.Files
  ExplorerOpenEffects(state, repository, filesShown, isOpen, scope, detect)
  Column(
    modifier = modifier
      .fillMaxSize()
      .background(oopbotColors.sidebar)
      .windowInsetsPadding(WindowInsets.statusBars.union(WindowInsets.displayCutout))
      .imePadding(),
  ) {
    ExplorerHeader(
      tabs = if (changesAvailable) ExplorerTab.entries else listOf(ExplorerTab.Files),
      shown = shownTab,
      changedFiles = (repository?.changes as? ChangesContent.Loaded)?.document?.sections?.size?.takeIf { trusted },
      onSelect = { tab -> folder?.let { graph.preferences.setExplorerTab(it, tab) } },
      onClose = onClose,
    )
    val content = Modifier.weight(1f)
    val refreshFiles = {
      scope.launch { state?.refresh() }
      scope.launch { detect() }
    }
    when {
      repository == null || shownTab == ExplorerTab.Files ->
        FilesPane(
          state,
          selected.path?.takeIf { selected.kind == shownKind },
          snackbar,
          onRefresh = { refreshFiles() },
          onOpenFile = { path -> onOpenFile(shownKind, path) },
          onSelectRoot = { rootKind = it },
          showRootPicker = !remote,
          modifier = content,
        )

      !trusted -> TrustPrompt(
        onTrust = { graph.preferences.trustRepository(repository.root) },
        onNotNow = { graph.preferences.setExplorerTab(repository.root, ExplorerTab.Files) },
        modifier = content,
      )

      else -> ExplorerChangesPane(repository, isOpen, snackbar, detect, onOpenCommit, content)
    }
  }
}

/**
 * Detects [repository] again, reading it with git only while [trusted], and says on [snackbar] why Changes went away
 * when it did. While Changes isn't there to say it, it also says why a remote workspace's host couldn't be reached,
 * with Connect when only connecting fixes it; the connect's dialogs show from here, and it detects again once
 * connected.
 */
@Composable
private fun rememberDetection(
  repository: GitWorkspace?,
  trusted: Boolean,
  snackbar: SnackbarStackState,
): suspend () -> Unit {
  val scope = rememberCoroutineScope()
  val notRepository = stringResource(R.string.git_no_longer_repository)
  val gitMissing = stringResource(R.string.git_no_longer_installed)
  val connectLabel = stringResource(R.string.remote_connect)
  val connector = rememberRemoteConnector()
  RemoteConnectDialogs(connector)
  val names = rememberFolderNames()
  val host = repository?.let { names.remote(it.root)?.host }
  return remember(repository, trusted, notRepository, gitMissing, connectLabel, connector, host) {
    {
      val message = when (repository?.detect(trusted)) {
        GitLoss.NotRepository -> notRepository
        GitLoss.GitMissing -> gitMissing
        null -> null
      }
      // The snackbar shows on its own, so a refresh that detected the loss needn't wait the 4 seconds it shows for.
      if (message != null) scope.launch { snackbar.show(message) }
      // While Changes shows, its own note says why the host couldn't be reached.
      val unreachable = repository?.takeIf { it.detection?.available != true }?.unreachable
      if (unreachable != null) {
        scope.launch {
          val connect = host?.takeIf { unreachable.needsConnect }
          if (snackbar.show(unreachable.text.resolve(), connectLabel.takeIf { connect != null }) && connect != null) {
            connector.connect(connect.id, connect.name) { scope.launch { repository.detect(trusted) } }
          }
        }
      }
    }
  }
}

/** The Files tab: its toolbar over the workspace's tree; failures other than the top folder's show on [snackbar]. */
@Composable
private fun FilesPane(
  state: FileExplorerState?,
  selectedPath: String?,
  snackbar: SnackbarStackState,
  onRefresh: () -> Unit,
  onOpenFile: (path: String) -> Unit,
  onSelectRoot: (FilesRootKind) -> Unit,
  showRootPicker: Boolean,
  modifier: Modifier,
) {
  val graph = LocalContext.current.appGraph
  val showHidden by graph.preferences.showHiddenFiles.collectAsStateWithLifecycle()
  val sort by graph.preferences.explorerSort.collectAsStateWithLifecycle()
  val scope = rememberCoroutineScope()
  val report = { error: String? -> if (error != null) scope.launch { snackbar.show(error) } }
  val entries = if (state == null) {
    emptyList()
  } else {
    remember(state.directories, state.expanded, showHidden, sort) {
      explorerRows(state.directories, state.expanded, showHidden, sort)
    }
  }
  val anyShownExpanded = state != null && !state.restoringScroll && showsExpandedFolder(entries, state.expanded)
  val context = LocalContext.current
  val names = rememberFolderNames()
  var trashOpen by remember { mutableStateOf(false) }
  val transfer = if (state == null) null else rememberFileTransfer(state, scope, report)
  Column(modifier = modifier) {
    if (showRootPicker && state != null) RootPicker(kind = state.kind, onSelect = onSelectRoot)
    ExplorerToolbar(
      sort = sort,
      showHidden = showHidden,
      refreshing = state?.refreshing == true,
      enabled = state?.directories?.isNotEmpty() == true,
      canCollapseAll = anyShownExpanded,
      actions = ToolbarActions(
        onCollapseAll = { state?.collapseAll(showHidden, sort) },
        onNew = { isDirectory ->
          if (isDirectory) state?.creatingFolderIn = ROOT_FOLDER else state?.creatingFileIn = ROOT_FOLDER
        },
        onRefresh = onRefresh,
        onOpenTrash = { trashOpen = true },
        onUpload = {
          transfer?.second?.onUploadHere?.invoke(
            app.oopbot.host.FileEntry("", ROOT_FOLDER, isDirectory = true, size = 0, modified = 0),
          )
        },
      ),
    )
    if (state != null) FilesSearchBar(state)
    if (transfer != null) TransferBar(transfer.first)
    if (state != null && state.checked.isNotEmpty()) SelectionBar(state, report)
    if (state != null && state.clipboard != null) ClipboardBar(state, report)
    if (state != null && trashOpen) TrashPanel(state, report) { trashOpen = false }
    if (state == null) return@Column
    LaunchedEffect(state, entries, state.relisted, state.refreshing) {
      if (!state.refreshing) state.restoreScroll(entries)
    }
    // Debounced search: a query/root/mode change cancels the pending run,
    // and the state's generation drops any answer that still lands late.
    LaunchedEffect(state, state.searchQuery, state.searchMode) {
      if (state.searchQuery.isBlank()) return@LaunchedEffect
      delay(SEARCH_DEBOUNCE_MILLIS)
      report(state.runSearch())
    }
    if (state.searchQuery.isNotBlank()) {
      SearchResults(
        state = state,
        onOpenFile = onOpenFile,
        onOpenFolder = { path ->
          state.clearSearch()
          scope.launch { state.expandTo(path) }
        },
        modifier = Modifier.weight(1f),
      )
      return@Column
    }
    ExplorerTree(
      state = state,
      entries = entries,
      selectedPath = selectedPath,
      actions = treeActions(state, scope, report, onOpenFile, context, names, transfer?.second ?: TransferActions()),
      modifier = Modifier.weight(1f),
    )
  }
}

/**
 * The explorer's tabs on a pill track, the shown one raised, Changes with its number of [changedFiles] once a diff has
 * loaded, and the close button.
 */
@Composable
private fun ExplorerHeader(
  tabs: List<ExplorerTab>,
  shown: ExplorerTab,
  changedFiles: Int?,
  onSelect: (ExplorerTab) -> Unit,
  onClose: () -> Unit,
) {
  val colors = oopbotColors
  Row(
    modifier = Modifier
      .padding(top = OopbotTokens.Spacing.s8)
      .fillMaxWidth()
      .height(56.dp)
      .padding(horizontal = OopbotTokens.Spacing.s12),
    verticalAlignment = Alignment.CenterVertically,
    horizontalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s8),
  ) {
    Row(
      modifier = Modifier
        .weight(1f)
        .height(42.dp)
        .clip(CircleShape)
        .background(colors.surface1)
        .padding(OopbotTokens.Spacing.s4),
      horizontalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s4),
    ) {
      for (tab in tabs) {
        ExplorerTabButton(
          tab = tab,
          active = tab == shown,
          count = changedFiles?.takeIf { tab == ExplorerTab.Changes && it > 0 },
          onClick = { onSelect(tab) },
          modifier = Modifier.weight(1f),
        )
      }
    }
    HeaderButton(
      icon = R.drawable.ic_lucide_x,
      contentDescription = stringResource(R.string.files_explorer_close),
      onClick = onClose,
      filled = true,
    )
  }
}

/**
 * An explorer tab: its icon and name, muted unless it's the [active] one, which is raised, then its [count] as a badge
 * that TalkBack skips, since the tab is named as before.
 */
@Composable
private fun ExplorerTabButton(tab: ExplorerTab, active: Boolean, count: Int?, onClick: () -> Unit, modifier: Modifier) {
  val colors = oopbotColors
  val tint = if (active) colors.foreground else colors.foregroundMuted
  Row(
    modifier = modifier
      .fillMaxHeight()
      .clip(CircleShape)
      .background(if (active) colors.surface2 else Color.Transparent)
      .clickable(onClick = onClick)
      .semantics { selected = active }
      .padding(horizontal = OopbotTokens.Spacing.s8),
    verticalAlignment = Alignment.CenterVertically,
    horizontalArrangement = Arrangement.spacedBy(7.dp, Alignment.CenterHorizontally),
  ) {
    LucideIcon(
      icon = when (tab) {
        ExplorerTab.Changes -> R.drawable.ic_lucide_git_commit_horizontal
        ExplorerTab.Files -> R.drawable.ic_lucide_folder
      },
      contentDescription = null,
      tint = tint,
    )
    Text(
      text = stringResource(
        when (tab) {
          ExplorerTab.Changes -> R.string.git_explorer_changes
          ExplorerTab.Files -> R.string.files_explorer_title
        },
      ),
      modifier = Modifier.weight(1f, fill = false),
      color = tint,
      fontSize = OopbotTokens.FontSize.base,
      fontWeight = FontWeight.SemiBold,
      maxLines = 1,
      overflow = TextOverflow.Ellipsis,
    )
    if (count != null) TabCount(count)
  }
}

@Composable
private fun TabCount(count: Int) {
  val colors = oopbotColors
  Text(
    text = count.toString(),
    modifier = Modifier
      .clearAndSetSemantics {}
      .background(colors.accentSoft, CircleShape)
      .defaultMinSize(minWidth = 20.dp)
      .padding(horizontal = OopbotTokens.Spacing.s6),
    color = colors.accent,
    fontSize = OopbotTokens.FontSize.sm,
    fontWeight = FontWeight.Bold,
    style = LocalTextStyle.current.copy(fontFeatureSettings = OopbotFonts.TABULAR),
    textAlign = TextAlign.Center,
    maxLines = 1,
  )
}

/**
 * The Files toolbar: the sort key, which a tap moves to the next one, and beside it the direction, which a tap
 * reverses; then Collapse all while [canCollapseAll], New folder, the dot-file toggle (raised while they're hidden) and
 * Refresh. Collapse all comes and goes at the start of that group, so the buttons after it stay put. The sort and
 * dot-file choices are saved to preferences directly.
 */
private class ToolbarActions(
  val onCollapseAll: () -> Unit,
  val onNew: (isDirectory: Boolean) -> Unit,
  val onRefresh: () -> Unit,
  val onOpenTrash: () -> Unit,
  val onUpload: () -> Unit,
)

@Composable
private fun ExplorerToolbar(
  sort: ExplorerSort,
  showHidden: Boolean,
  refreshing: Boolean,
  enabled: Boolean,
  canCollapseAll: Boolean,
  actions: ToolbarActions,
) {
  val colors = oopbotColors
  val preferences = LocalContext.current.appGraph.preferences
  Row(
    modifier = Modifier
      .fillMaxWidth()
      .height(44.dp)
      .padding(start = OopbotTokens.Spacing.s16, end = OopbotTokens.Spacing.s12),
    verticalAlignment = Alignment.CenterVertically,
    horizontalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s2),
  ) {
    SortKeyButton(sort.key, onClick = { preferences.setExplorerSort(sort.next()) })
    ToolbarButton(
      icon = if (sort.descending) R.drawable.ic_lucide_arrow_down else R.drawable.ic_lucide_arrow_up,
      contentDescription = stringResource(
        if (sort.descending) R.string.files_sort_descending else R.string.files_sort_ascending,
      ),
      onClick = { preferences.setExplorerSort(sort.reversed()) },
    )
    Spacer(modifier = Modifier.weight(1f))
    if (canCollapseAll) {
      ToolbarButton(
        R.drawable.ic_lucide_chevrons_down_up,
        stringResource(R.string.files_collapse_all),
        actions.onCollapseAll,
      )
    }
    ToolbarButton(
      R.drawable.ic_lucide_folder_plus,
      stringResource(R.string.files_new_folder),
      { actions.onNew(true) },
      enabled,
    )
    ToolbarButton(
      R.drawable.ic_lucide_file_pen,
      stringResource(R.string.files_new_file),
      { actions.onNew(false) },
      enabled,
    )
    ToolbarButton(R.drawable.ic_lucide_upload, stringResource(R.string.files_upload), actions.onUpload, enabled)
    ToolbarButton(R.drawable.ic_lucide_trash_2, stringResource(R.string.files_trash), actions.onOpenTrash, enabled)
    ToolbarButton(
      icon = if (showHidden) R.drawable.ic_lucide_eye else R.drawable.ic_lucide_eye_off,
      contentDescription = stringResource(if (showHidden) R.string.files_hide_hidden else R.string.files_show_hidden),
      onClick = { preferences.setShowHiddenFiles(!showHidden) },
      background = if (showHidden) Color.Transparent else colors.surface2,
    )
    if (refreshing) {
      Box(modifier = Modifier.size(TOOLBAR_BUTTON_SIZE), contentAlignment = Alignment.Center) {
        Spinner(OopbotTokens.IconSize.md, stringResource(R.string.files_refreshing))
      }
    } else {
      ToolbarButton(R.drawable.ic_lucide_refresh_cw, stringResource(R.string.files_refresh), actions.onRefresh, enabled)
    }
  }
}

@Composable
private fun ToolbarButton(
  icon: Int,
  contentDescription: String,
  onClick: () -> Unit,
  enabled: Boolean = true,
  background: Color = Color.Transparent,
) {
  RoundIconButton(
    icon = icon,
    contentDescription = contentDescription,
    onClick = onClick,
    modifier = Modifier.size(TOOLBAR_BUTTON_SIZE),
    enabled = enabled,
    background = background,
    tint = oopbotColors.foregroundMuted,
  )
}

/**
 * The sort trigger: the current key's name, small and muted, in an outlined pill that a tap moves to the next key. The
 * pill is as wide as the longest key name, so the direction arrow beside it stays put as the key changes.
 */
@Composable
private fun SortKeyButton(key: SortKey, onClick: () -> Unit) {
  val label = sortKeyLabel(key)
  val description = stringResource(R.string.files_sort_by, label)
  Box(
    modifier = Modifier
      .height(28.dp)
      .clip(CircleShape)
      .border(1.dp, oopbotColors.border, CircleShape)
      .clickable(onClick = onClick)
      .semantics { contentDescription = description }
      .padding(horizontal = OopbotTokens.Spacing.s12),
    contentAlignment = Alignment.Center,
  ) {
    for (other in SortKey.entries) {
      if (other != key) SortKeyLabel(sortKeyLabel(other), Modifier.alpha(0f).clearAndSetSemantics {})
    }
    SortKeyLabel(label)
  }
}

@Composable
private fun SortKeyLabel(text: String, modifier: Modifier = Modifier) {
  Text(text = text, modifier = modifier, color = oopbotColors.foregroundMuted, fontSize = OopbotTokens.FontSize.meta)
}

@Composable
private fun sortKeyLabel(key: SortKey): String = stringResource(
  when (key) {
    SortKey.Name -> R.string.files_sort_name
    SortKey.Size -> R.string.files_sort_size
    SortKey.Date -> R.string.files_sort_date
  },
)

private val TOOLBAR_BUTTON_SIZE = 32.dp

/** How long typing pauses before a search walks the root. */
private const val SEARCH_DEBOUNCE_MILLIS = 300L
