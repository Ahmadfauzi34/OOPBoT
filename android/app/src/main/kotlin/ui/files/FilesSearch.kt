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
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import app.oopbot.R
import app.oopbot.host.SearchHit
import app.oopbot.host.SearchMode
import app.oopbot.ui.components.SearchField
import app.oopbot.ui.theme.OopbotTokens
import app.oopbot.ui.theme.oopbotColors
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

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

/**
 * Runs the search for the current query/mode in this root. An answer that
 * arrives after the query, mode, or root moved on is dropped, never shown.
 * Returns why it couldn't run.
 */
internal suspend fun FileExplorerState.runSearch(): String? {
  if (searching) {
    // One walk in flight: the newest query replaces any pending one
    // instead of queueing another multi-second search on the engine.
    searchPending = true
    return null
  }
  val searcher = searcher ?: return null
  searching = true
  try {
    var failure: String? = null
    do {
      searchPending = false
      val query = searchQuery.trim()
      val mode = searchMode
      val generation = ++searchGeneration
      if (query.isEmpty()) {
        searchHits = emptyList()
        searchTruncated = false
        failure = null
        continue
      }
      var hits = emptyList<SearchHit>()
      var truncated = false
      // NonCancellable: the request is already on the engine's sequential
      // queue; cancelling the wait would only let the next query queue
      // behind a walk nobody is waiting for.
      val failed = withContext(NonCancellable) {
        attempt {
          val results = searcher.search(root, kind, query, mode)
          hits = results.hits
          truncated = results.truncated
        }
      }
      if (generation == searchGeneration && !searchPending) {
        if (failed == null) {
          searchHits = hits
          searchTruncated = truncated
        }
        failure = settle(failed)
      }
    } while (searchPending)
    return failure
  } finally {
    searching = false
    searchPending = false
  }
}

/** Clears the search, back to the tree; an in-flight answer is dropped by the generation bump. */
internal fun FileExplorerState.clearSearch() {
  searchGeneration++
  searchQuery = ""
  searchHits = emptyList()
  searchTruncated = false
  if (searching) searchPending = true
}

/** Expands every folder down to [path] (a search hit folder) and lists them, keeping the rest of the tree. */
internal suspend fun FileExplorerState.expandTo(path: String) {
  val parts = path.split('/')
  expanded += parts.indices.map { parts.take(it + 1).joinToString("/") }
  refresh()
}

/**
 * The search section of the Files pane: the bar, the debounced run, and
 * the hits while a query stands. Returns whether hits are showing, so
 * the pane hides the tree under them.
 */
@Composable
internal fun FilesSearchSection(
  state: FileExplorerState,
  report: (String?) -> Unit,
  onOpenFile: (path: String) -> Unit,
  modifier: Modifier = Modifier,
): Boolean {
  val scope = rememberCoroutineScope()
  FilesSearchBar(state)
  // Debounced search: a query/root/mode change cancels the pending run,
  // and the state's generation drops any answer that still lands late.
  LaunchedEffect(state, state.searchQuery, state.searchMode) {
    if (state.searchQuery.isBlank()) return@LaunchedEffect
    delay(SEARCH_DEBOUNCE_MILLIS)
    report(state.runSearch())
  }
  if (state.searchQuery.isBlank()) return false
  SearchResults(
    state = state,
    onOpenFile = onOpenFile,
    onOpenFolder = { path ->
      state.clearSearch()
      scope.launch { state.expandTo(path) }
    },
    modifier = modifier,
  )
  return true
}

/** How long typing pauses before a search walks the root. */
private const val SEARCH_DEBOUNCE_MILLIS = 300L
