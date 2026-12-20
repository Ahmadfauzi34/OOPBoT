package app.oopbot.ui.files

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import app.oopbot.R
import app.oopbot.host.SearchHit
import app.oopbot.host.SearchMode
import app.oopbot.ui.components.SearchField
import app.oopbot.ui.theme.OopbotTokens
import app.oopbot.ui.theme.oopbotColors

/**
 * The Files search row: a field over the active root, a name/content mode
 * toggle, and clear. Typing only edits [FileExplorerState.searchQuery];
 * the pane debounces and runs the search, so a half-typed query never
 * walks the tree.
 */
@Composable
internal fun FilesSearchBar(state: FileExplorerState) {
  Column {
    SearchField(
      query = state.searchQuery,
      onQueryChange = { state.searchQuery = it },
      placeholder = stringResource(R.string.files_search_placeholder),
    )
    if (state.searchQuery.isNotBlank()) {
      BarRow {
        BarAction(
          label = stringResource(R.string.files_search_name),
          emphasized = state.searchMode == SearchMode.Name,
          onClick = { state.searchMode = SearchMode.Name },
        )
        BarAction(
          label = stringResource(R.string.files_search_content),
          emphasized = state.searchMode == SearchMode.Content,
          onClick = { state.searchMode = SearchMode.Content },
        )
        BarAction(stringResource(R.string.files_cancel)) { state.clearSearch() }
      }
    }
  }
}

/**
 * Search hits in place of the tree: path, and for content hits the first
 * matching line. Tapping a file opens it; tapping a folder expands the
 * tree down to it and returns to the tree. A truncated walk says so —
 * more may match than is shown.
 */
@Composable
internal fun SearchResults(
  state: FileExplorerState,
  onOpenFile: (path: String) -> Unit,
  onOpenFolder: (path: String) -> Unit,
  modifier: Modifier = Modifier,
) {
  val colors = oopbotColors
  Column(modifier = modifier) {
    if (state.searchTruncated) {
      Text(
        text = stringResource(R.string.files_search_truncated, state.searchHits.size),
        modifier = Modifier.padding(horizontal = OopbotTokens.Spacing.s16, vertical = OopbotTokens.Spacing.s4),
        color = colors.foregroundMuted,
        fontSize = OopbotTokens.FontSize.meta,
      )
    }
    if (!state.searching && state.searchHits.isEmpty()) {
      Text(
        text = stringResource(R.string.files_search_empty),
        modifier = Modifier.padding(horizontal = OopbotTokens.Spacing.s16, vertical = OopbotTokens.Spacing.s8),
        color = colors.foregroundMuted,
        fontSize = OopbotTokens.FontSize.base,
      )
    }
    LazyColumn(modifier = Modifier.weight(1f)) {
      items(state.searchHits, key = { it.path }) { hit ->
        SearchHitRow(hit) {
          if (hit.isDirectory) onOpenFolder(hit.path) else onOpenFile(hit.path)
        }
      }
    }
  }
}

@Composable
private fun SearchHitRow(hit: SearchHit, onClick: () -> Unit) {
  val colors = oopbotColors
  Column(
    modifier = Modifier
      .fillMaxWidth()
      .clickable(onClick = onClick)
      .padding(horizontal = OopbotTokens.Spacing.s16, vertical = OopbotTokens.Spacing.s6),
  ) {
    Row {
      Text(
        text = hit.name,
        color = colors.foreground,
        fontSize = OopbotTokens.FontSize.base,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
      )
    }
    Text(
      text = hit.path,
      color = colors.foregroundMuted,
      fontSize = OopbotTokens.FontSize.meta,
      maxLines = 1,
      overflow = TextOverflow.Ellipsis,
    )
    if (hit.snippet != null) {
      Text(
        text = stringResource(R.string.files_search_snippet, hit.line ?: 0, hit.snippet),
        color = colors.foregroundMuted,
        fontSize = OopbotTokens.FontSize.meta,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
      )
    }
  }
}
