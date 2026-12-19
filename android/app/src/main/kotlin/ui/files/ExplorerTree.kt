package app.oopbot.ui.files

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.oopbot.R
import app.oopbot.host.FileEntry
import app.oopbot.ui.components.LucideIcon
import app.oopbot.ui.remote.RemoteConnectAction
import app.oopbot.ui.theme.OopbotTokens
import app.oopbot.ui.theme.oopbotColors

/**
 * [state]'s tree as [entries], the rows [explorerRows] gives for it: its failure, or a spinner until the top folder is
 * listed and a restored tree is scrolled back, then the rows under the new folder's name field while one is being
 * created.
 */
@Composable
internal fun ExplorerTree(
  state: FileExplorerState,
  entries: List<ExplorerRow.Entry>,
  selectedPath: String?,
  actions: ExplorerTreeActions,
  modifier: Modifier,
) {
  val failure = state.failure
  val listed = ROOT_FOLDER in state.directories
  if (failure != null && !listed) {
    TreeFailure(failure, state, actions.onRetry, modifier)
    return
  }
  if (!listed || state.restoringScroll) {
    CenterNote(modifier) {
      Spinner(OopbotTokens.IconSize.md, contentDescription = null)
      Text(
        stringResource(R.string.files_loading),
        color = oopbotColors.foregroundMuted,
        fontSize = OopbotTokens.FontSize.base,
      )
    }
    return
  }
  val creatingIn = state.creatingFolderIn ?: state.creatingFileIn
  val rows = withNewEntryRow(entries, creatingIn, state.creatingFolderIn != null)
  if (rows.isEmpty()) {
    val folderEmpty = state.directories[ROOT_FOLDER].isNullOrEmpty()
    CenterNote(modifier) {
      Text(
        text = stringResource(if (folderEmpty) R.string.files_empty else R.string.files_empty_visible),
        color = oopbotColors.foregroundMuted,
        fontSize = OopbotTokens.FontSize.base,
      )
    }
    return
  }
  TreeRows(state, rows, selectedPath, actions, modifier)
}

/** [entries] with the new entry's name field in its parent folder: at the top for the root, else under the parent. */
private fun withNewEntryRow(
  entries: List<ExplorerRow.Entry>,
  creatingIn: String?,
  isDirectory: Boolean,
): List<ExplorerRow> {
  if (creatingIn == null) return entries
  val parentIndex = entries.indexOfFirst { it.entry.path == creatingIn }
  if (parentIndex < 0) return listOf(ExplorerRow.NewEntry(creatingIn, 0, isDirectory)) + entries
  return entries.toMutableList<ExplorerRow>().apply {
    add(parentIndex + 1, ExplorerRow.NewEntry(creatingIn, entries[parentIndex].depth + 1, isDirectory))
  }
}

@Composable
private fun TreeRows(
  state: FileExplorerState,
  rows: List<ExplorerRow>,
  selectedPath: String?,
  actions: ExplorerTreeActions,
  modifier: Modifier,
) {
  val navigationBar = WindowInsets.navigationBars.asPaddingValues()
  LazyColumn(
    modifier = modifier.fillMaxWidth(),
    state = state.list,
    contentPadding = PaddingValues(
      top = OopbotTokens.Spacing.s8,
      bottom = OopbotTokens.Spacing.s16 + navigationBar.calculateBottomPadding(),
    ),
  ) {
    items(rows, key = { row -> if (row is ExplorerRow.Entry) row.entry.path else NEW_FOLDER_KEY }) { row ->
      when (row) {
        is ExplorerRow.NewEntry -> NewEntryRow(
          depth = row.depth,
          isDirectory = row.isDirectory,
          onCommit = { name ->
            if (row.isDirectory) actions.onCreateFolder(row.parent, name) else actions.onCreateFile(row.parent, name)
          },
          onCancel = {
            state.creatingFolderIn = null
            state.creatingFileIn = null
          },
        )

        is ExplorerRow.Entry -> EntryRow(
          entry = row.entry,
          depth = row.depth,
          expanded = row.entry.path in state.expanded,
          loading = row.entry.path in state.loading,
          selected = row.entry.path == selectedPath,
          actions = actions,
        )
      }
    }
  }
}

/** A tree row: 8dp in plus 12dp a level, a 16dp chevron or file icon, and the name at 76% strength. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun EntryRow(
  entry: FileEntry,
  depth: Int,
  expanded: Boolean,
  loading: Boolean,
  selected: Boolean,
  actions: ExplorerTreeActions,
) {
  var menuOpen by remember { mutableStateOf(false) }
  var renaming by remember { mutableStateOf(false) }
  var showingProperties by remember { mutableStateOf(false) }
  val onClick = { if (entry.isDirectory) actions.onToggle(entry) else actions.onOpenFile(entry.path) }
  Box {
    TreeRow(
      depth,
      modifier = Modifier
        .background(if (selected) oopbotColors.accentSoft else Color.Transparent)
        .combinedClickable(onClick = onClick, onLongClick = { menuOpen = true }),
    ) {
      when {
        !entry.isDirectory -> Image(
          painter = painterResource(fileIcon(entry.name)),
          contentDescription = null,
          modifier = Modifier.size(OopbotTokens.IconSize.md),
        )

        loading -> Spinner(OopbotTokens.IconSize.sm, contentDescription = null)

        else -> Chevron(expanded)
      }
      Text(
        text = entry.name,
        modifier = Modifier.weight(1f),
        color = oopbotColors.foreground.copy(alpha = NAME_ALPHA),
        fontSize = OopbotTokens.FontSize.base,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
      )
    }
    DropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
      EntryMenuItem(
        label = stringResource(
          if (entry.isDirectory) R.string.files_new_folder_here else R.string.files_new_folder,
        ),
      ) {
        menuOpen = false
        actions.onNewFolderHere(entry)
      }
      EntryMenuItem(
        label = stringResource(
          if (entry.isDirectory) R.string.files_new_file_here else R.string.files_new_file,
        ),
      ) {
        menuOpen = false
        actions.onNewFileHere(entry)
      }
      EntryMenuItem(label = stringResource(R.string.files_rename)) {
        menuOpen = false
        renaming = true
      }
      EntryMenuItem(label = stringResource(R.string.file_copy_path)) {
        menuOpen = false
        actions.onCopyPath(entry)
      }
      EntryMenuItem(label = stringResource(R.string.files_properties)) {
        menuOpen = false
        showingProperties = true
      }
    }
    if (renaming) {
      RenameDialog(
        entry = entry,
        onDismiss = { renaming = false },
        onRename = { name ->
          renaming = false
          actions.onRename(entry, name)
        },
      )
    }
    if (showingProperties) {
      PropertiesDialog(entry, actions.fullPath(entry)) { showingProperties = false }
    }
  }
}

@Composable
private fun EntryMenuItem(label: String, onClick: () -> Unit) {
  DropdownMenuItem(text = { Text(label) }, onClick = onClick)
}

/**
 * The draft row for a new entry: a closed folder's chevron or a file icon, and a name field that takes focus. Done
 * or leaving the field commits a name; an empty one cancels.
 */
@Composable
private fun NewEntryRow(depth: Int, isDirectory: Boolean, onCommit: (String) -> Unit, onCancel: () -> Unit) {
  val colors = oopbotColors
  var name by remember { mutableStateOf("") }
  var settled by remember { mutableStateOf(false) }
  var focused by remember { mutableStateOf(false) }
  val focusRequester = remember { FocusRequester() }
  val commit = {
    if (!settled) {
      settled = true
      val trimmed = name.trim()
      if (trimmed.isEmpty()) onCancel() else onCommit(trimmed)
    }
  }
  LaunchedEffect(Unit) { focusRequester.requestFocus() }
  TreeRow(depth = depth) {
    if (isDirectory) {
      Chevron(expanded = false)
    } else {
      Image(
        painter = painterResource(R.drawable.ic_file_default),
        contentDescription = null,
        modifier = Modifier.size(OopbotTokens.IconSize.md),
      )
    }
    BasicTextField(
      value = name,
      onValueChange = { name = it },
      modifier = Modifier
        .weight(1f)
        .focusRequester(focusRequester)
        .onFocusChanged { state ->
          if (focused && !state.isFocused) commit()
          focused = state.isFocused
        },
      singleLine = true,
      textStyle = LocalTextStyle.current.merge(
        TextStyle(color = colors.foreground, fontSize = OopbotTokens.FontSize.base),
      ),
      cursorBrush = SolidColor(colors.accent),
      keyboardOptions = KeyboardOptions(
        capitalization = KeyboardCapitalization.None,
        autoCorrectEnabled = false,
        imeAction = ImeAction.Done,
      ),
      keyboardActions = KeyboardActions(onDone = { commit() }),
      decorationBox = { field ->
        Box {
          if (name.isEmpty()) {
            Text(
              text = stringResource(
                if (isDirectory) R.string.files_folder_placeholder else R.string.files_file_placeholder,
              ),
              color = colors.foregroundExtraMuted,
              fontSize = OopbotTokens.FontSize.base,
            )
          }
          field()
        }
      },
    )
  }
}

/** A tree row's shape: a rounded row inset from the panel's sides, so a highlight reads as a pill. */
@Composable
private fun TreeRow(depth: Int, modifier: Modifier = Modifier, content: @Composable RowScope.() -> Unit) {
  Row(
    modifier = Modifier
      .padding(horizontal = OopbotTokens.Spacing.s8)
      .fillMaxWidth()
      .clip(RoundedCornerShape(OopbotTokens.Radius.md))
      .then(modifier)
      .padding(
        start = OopbotTokens.Spacing.s8 + INDENT_PER_LEVEL * depth,
        end = OopbotTokens.Spacing.s8,
        top = OopbotTokens.Spacing.s8,
        bottom = OopbotTokens.Spacing.s8,
      ),
    verticalAlignment = Alignment.CenterVertically,
    horizontalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s8),
  ) {
    content()
  }
}

/** A folder's chevron, pointing right and turning down once the folder is open. */
@Composable
private fun Chevron(expanded: Boolean) {
  LucideIcon(
    icon = R.drawable.ic_lucide_chevron_right,
    contentDescription = null,
    modifier = Modifier.rotate(if (expanded) 90f else 0f),
    tint = oopbotColors.foregroundExtraMuted,
  )
}

/** Whether [Spinner] runs its infinite progress animation; false for side panels composed off-screen. */
internal val LocalSpinnersAnimate = compositionLocalOf { true }

/** A loading spinner in a 16dp icon slot; [contentDescription] names it when nothing else says what loads. */
@Composable
internal fun Spinner(size: Dp, contentDescription: String?) {
  val animate = LocalSpinnersAnimate.current
  Box(
    modifier = Modifier
      .size(OopbotTokens.IconSize.md)
      .semantics { if (contentDescription != null) this.contentDescription = contentDescription },
    contentAlignment = Alignment.Center,
  ) {
    if (animate) {
      CircularProgressIndicator(
        modifier = Modifier.size(size),
        color = oopbotColors.foregroundMuted,
        strokeWidth = 1.5.dp,
      )
    }
  }
}

/** Why [state]'s top folder couldn't be listed, Connect when connecting to its remote host would fix it, and Retry. */
@Composable
private fun TreeFailure(message: String, state: FileExplorerState, onRetry: () -> Unit, modifier: Modifier) {
  val colors = oopbotColors
  CenterNote(modifier) {
    Text(
      text = message,
      color = colors.destructive,
      fontSize = OopbotTokens.FontSize.base,
      textAlign = TextAlign.Center,
    )
    RemoteConnectAction(cwd = state.root, code = state.failureCode, onConnected = onRetry)
    Text(
      text = stringResource(R.string.files_retry),
      modifier = Modifier
        .clip(CircleShape)
        .background(colors.surface2)
        .clickable(onClick = onRetry)
        .padding(horizontal = OopbotTokens.Spacing.s16, vertical = OopbotTokens.Spacing.s8),
      color = colors.foreground,
      fontSize = OopbotTokens.FontSize.base,
      fontWeight = FontWeight.SemiBold,
    )
  }
}

@Composable
private fun CenterNote(modifier: Modifier, content: @Composable () -> Unit) {
  Column(
    modifier = modifier.fillMaxSize().padding(OopbotTokens.Spacing.s16),
    verticalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s8, Alignment.CenterVertically),
    horizontalAlignment = Alignment.CenterHorizontally,
  ) {
    content()
  }
}

/** The side panels' highlight for a selected row: one surface step above the panel's surface0. */
@Composable
internal fun sidebarHighlight(): Color = oopbotColors.surface2

/** Tree names sit at 76% strength, so the file icons' colours lead. */
private const val NAME_ALPHA = 0.76f

private val INDENT_PER_LEVEL = 12.dp
